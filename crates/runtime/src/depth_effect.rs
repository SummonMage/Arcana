//! Common Core3d depth postprocess shader ABI and pipeline variants.

use std::{borrow::Cow, num::NonZeroU64};

use bevy::{
    image::BevyDefault,
    prelude::Camera3d,
    render::{
        render_resource::{BindGroupLayout, RenderPipeline, TextureFormat, TextureUsages},
        renderer::RenderDevice,
        view::ViewTarget,
    },
};
use wgpu::naga;

use crate::sky::live::{bound_loops, checked};

const VERTEX: &str = "
@vertex fn fullscreen(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    let points = array(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(points[vertex], 0.0, 1.0);
}";
const DEPTH: [&str; 2] = [
    "
@group(0) @binding(1) var depth: texture_depth_2d;
fn scene_depth(pixel: vec2<i32>) -> f32 {
    return textureLoad(depth, pixel, 0);
}",
    "
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
fn scene_depth(pixel: vec2<i32>) -> f32 {
    var nearest = 0.0;
    for (var sample = 0u; sample < textureNumSamples(depth); sample += 1u) {
        nearest = max(nearest, textureLoad(depth, pixel, i32(sample)));
    }
    return nearest;
}",
];

pub(crate) fn enable_depth_sampling(camera: &mut Camera3d) {
    let usage = TextureUsages::from(camera.depth_texture_usages);
    camera.depth_texture_usages = (usage | TextureUsages::TEXTURE_BINDING).into();
}

/// Indexed by multisampled depth, then HDR color.
pub(crate) type Variants = [[RenderPipeline; 2]; 2];

pub(crate) fn layouts(device: &RenderDevice, min_size: NonZeroU64) -> [BindGroupLayout; 2] {
    std::array::from_fn(|msaa| {
        device.create_bind_group_layout(
            "arcana_depth_effect",
            &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: Some(min_size),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: msaa != 0,
                    },
                    count: None,
                },
            ],
        )
    })
}

pub(crate) fn build_variants(
    device: &wgpu::Device,
    layouts: &[BindGroupLayout; 2],
    source: &str,
    blend: wgpu::BlendState,
) -> Result<Variants, String> {
    if source.len() > 64 * 1024 {
        return Err("Shader source exceeds 64 KiB.".into());
    }
    let parse = |depth: &str| {
        let full = format!("{VERTEX}\n{depth}\n{source}");
        let mut ir =
            naga::front::wgsl::parse_str(&full).map_err(|error| error.emit_to_string(&full))?;
        bound_loops(&mut ir);
        Ok::<_, String>(ir)
    };
    let modules = [parse(DEPTH[0])?, parse(DEPTH[1])?];
    checked(device, || {
        let mut modules = modules.into_iter();
        std::array::from_fn(|msaa| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("arcana_depth_effect"),
                source: wgpu::ShaderSource::Naga(Cow::Owned(modules.next().unwrap())),
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("arcana_depth_effect"),
                bind_group_layouts: &[&layouts[msaa]],
                push_constant_ranges: &[],
            });
            [
                TextureFormat::bevy_default(),
                ViewTarget::TEXTURE_FORMAT_HDR,
            ]
            .map(|format| {
                device
                    .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("arcana_depth_effect"),
                        layout: Some(&layout),
                        vertex: wgpu::VertexState {
                            module: &module,
                            entry_point: Some("fullscreen"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        fragment: Some(wgpu::FragmentState {
                            module: &module,
                            entry_point: Some("fragment"),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format,
                                blend: Some(blend),
                                write_mask: wgpu::ColorWrites::COLOR,
                            })],
                        }),
                        primitive: Default::default(),
                        depth_stencil: None,
                        multisample: Default::default(),
                        multiview: None,
                        cache: None,
                    })
                    .into()
            })
        })
    })
}
