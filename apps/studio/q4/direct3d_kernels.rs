//! S2's large fixed-width kernels share the pinned mage-inference device.
use anyhow::{Result, ensure};
use mage_inference::gpu::Vulkan;
use std::sync::{OnceLock, mpsc};
use wgpu::{BufferUsages as Usage, util::DeviceExt};

pub(super) fn run(
    gpu: &Vulkan,
    shader: &'static str,
    cache: &'static OnceLock<wgpu::ComputePipeline>,
    params: [u32; 4],
    inputs: &[&[u8]],
    groups: [u32; 2],
    output_len: usize,
) -> Result<Vec<f32>> {
    let device = gpu.device();
    let limit = device.limits().max_storage_buffer_binding_size as usize;
    ensure!(output_len <= limit / 4 && inputs.iter().all(|x| x.len() <= limit),
        "S2 tensor exceeds Vulkan buffer limit");
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = cache.get_or_init(|| {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("S2"),
            source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("S2"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        })
    });
    let upload = |contents, usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None, contents, usage,
        })
    };
    let allocate = |usage| device.create_buffer(&wgpu::BufferDescriptor {
        label: None, size: output_len as u64 * 4, usage, mapped_at_creation: false,
    });
    let params = upload(bytemuck::cast_slice(&params), Usage::UNIFORM);
    let inputs: Vec<_> = inputs.iter().map(|x| upload(x, Usage::STORAGE)).collect();
    let output = allocate(Usage::STORAGE | Usage::COPY_SRC);
    let readback = allocate(Usage::COPY_DST | Usage::MAP_READ);
    let entries: Vec<_> = [&params].into_iter().chain(&inputs).chain([&output])
        .enumerate().map(|(i, b)| wgpu::BindGroupEntry {
            binding: i as u32, resource: b.as_entire_binding(),
        }).collect();
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(groups[0], groups[1], 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, Some(output.size()));
    let submission = gpu.queue().submit([encoder.finish()]);
    let validation = validation.pop();
    let oom = oom.pop();
    if let Some(err) = pollster::block_on(validation).or_else(|| pollster::block_on(oom)) {
        anyhow::bail!("S2 kernel failed: {err}");
    }
    let slice = readback.slice(..);
    let (tx, rx) = mpsc::sync_channel(1);
    slice.map_async(wgpu::MapMode::Read, move |status| { let _ = tx.send(status); });
    device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })?;
    rx.recv()??;
    let result = bytemuck::cast_slice(&slice.get_mapped_range()?).to_vec();
    readback.unmap();
    Ok(result)
}
