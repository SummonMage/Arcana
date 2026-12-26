//! Windowless software Vulkan counterparts of Bevy's advanced shader examples.
#![cfg(feature = "sky")]

use bevy::{
    prelude::{Cuboid, Mesh, Rectangle, default},
    render::render_resource::{
        BindGroupLayoutEntries,
        binding_types::{sampler, texture_2d, texture_depth_2d},
    },
    tasks::block_on,
};
use std::{sync::mpsc, time::Duration};
use wgpu::{
    util::{BufferInitDescriptor, DeviceExt},
    *,
};

// An RGBA8 row occupies exactly one aligned copy row.
const SIDE: u32 = COPY_BYTES_PER_ROW_ALIGNMENT / 4;
const SIZE: Extent3d = Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 };
const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
const DEPTH: TextureFormat = TextureFormat::Depth32Float;

fn software_device() -> (Device, Queue) {
    let instance = Instance::new(InstanceDescriptor {
        backends: Backends::VULKAN,
        ..InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on(instance.request_adapter(&RequestAdapterOptions {
        force_fallback_adapter: std::env::var_os("ARCANA_TEST_HARDWARE").is_none(),
        ..default()
    })).expect("Vulkan adapter");
    assert_eq!(adapter.get_info().device_type == DeviceType::Cpu,
               std::env::var_os("ARCANA_TEST_HARDWARE").is_none());
    block_on(adapter.request_device(&default())).unwrap()
}

fn texture(device: &Device, size: Extent3d, format: TextureFormat, usage: TextureUsages) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: None, size, format, usage,
        dimension: TextureDimension::D2,
        mip_level_count: 1, sample_count: 1, view_formats: &[],
    })
}

fn render(record: impl FnOnce(&Device, &Queue, &mut CommandEncoder, &Texture)) -> Vec<[u8; 4]> {
    let (device, queue) = software_device();
    let target = texture(&device, SIZE, COLOR, TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC);
    let mut encoder = device.create_command_encoder(&default());
    record(&device, &queue, &mut encoder, &target);
    let staging = device.create_buffer(&BufferDescriptor {
        label: None,
        size: u64::from(SIDE * SIDE * 4),
        usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &staging,
            layout: TexelCopyBufferLayout { bytes_per_row: Some(SIDE * 4), ..default() },
        },
        SIZE,
    );
    let index = queue.submit([encoder.finish()]);
    let slice = staging.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(MapMode::Read, move |result| tx.send(result).unwrap());
    device.poll(PollType::Wait {
        submission_index: Some(index), timeout: Some(Duration::from_secs(30)),
    }).unwrap();
    rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    let pixels = slice.get_mapped_range().unwrap().chunks_exact(4)
        .map(|rgba| rgba.try_into().unwrap()).collect();
    staging.unmap();
    pixels
}

// Both Bevy primitives pack position, normal, and UV0 in attribute-ID order.
// The second stream matches InstanceData: position + scale, then linear RGBA.
const VERTICES: VertexBufferLayout = VertexBufferLayout {
    array_stride: 32,
    step_mode: VertexStepMode::Vertex,
    attributes: &vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2],
};
const INSTANCES: VertexBufferLayout = VertexBufferLayout {
    array_stride: 32,
    step_mode: VertexStepMode::Instance,
    attributes: &vertex_attr_array![3 => Float32x4, 4 => Float32x4],
};

struct Material {
    layout: BindGroupLayout,
    group: BindGroup,
}

fn draw(
    device: &Device,
    encoder: &mut CommandEncoder,
    target: &Texture,
    mesh: Mesh,
    source: &str,
    instances: &[[f32; 8]],
    material: Option<Material>,
) {
    let module = device.create_shader_module(ShaderModuleDescriptor {
        label: None, source: ShaderSource::Wgsl(source.into()),
    });
    let layout = material.as_ref().map(|m| device.create_pipeline_layout(&PipelineLayoutDescriptor {
        bind_group_layouts: &[Some(&m.layout)], ..default()
    }));
    let depth_only = target.format() == DEPTH;
    let buffers = [Some(VERTICES), Some(INSTANCES)];
    let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
        label: None, layout: layout.as_ref(),
        vertex: VertexState {
            module: &module, entry_point: Some("vertex"), compilation_options: default(),
            buffers: if instances.is_empty() { &buffers[..1] } else { &buffers },
        },
        primitive: default(),
        depth_stencil: depth_only.then_some(DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::Greater),
            stencil: default(), bias: default(),
        }),
        multisample: default(),
        fragment: (!depth_only).then_some(FragmentState {
            module: &module, entry_point: Some("fragment"), compilation_options: default(),
            targets: &[Some(COLOR.into())],
        }),
        multiview_mask: None, cache: None,
    });
    let buffer = |contents: &[u8], usage| device.create_buffer_init(&BufferInitDescriptor {
        label: None, contents, usage,
    });
    let vertices = buffer(&mesh.create_packed_vertex_buffer_data(), BufferUsages::VERTEX);
    let indices = buffer(mesh.get_index_buffer_bytes().unwrap(), BufferUsages::INDEX);
    let view = target.create_view(&default());
    let colors = [Some(RenderPassColorAttachment {
        view: &view, depth_slice: None, resolve_target: None,
        ops: Operations { load: LoadOp::Clear(Color::BLACK), store: StoreOp::Store },
    })];
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        color_attachments: if depth_only { &[] } else { &colors },
        depth_stencil_attachment: depth_only.then_some(RenderPassDepthStencilAttachment {
            view: &view,
            depth_ops: Some(Operations { load: LoadOp::Clear(0.), store: StoreOp::Store }),
            stencil_ops: None,
        }),
        ..default()
    });
    pass.set_pipeline(&pipeline);
    if let Some(material) = material {
        pass.set_bind_group(0, &material.group, &[]);
    }
    pass.set_vertex_buffer(0, vertices.slice(..));
    if !instances.is_empty() {
        let bytes: Vec<u8> = instances.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let data = buffer(&bytes, BufferUsages::VERTEX);
        pass.set_vertex_buffer(1, data.slice(..));
    }
    let index_data = mesh.indices().unwrap();
    pass.set_index_buffer(indices.slice(..), index_data.into());
    pass.draw_indexed(0..index_data.len() as u32, 0, 0..instances.len().max(1) as u32);
}

#[test]
#[ignore = "requires software Vulkan"]
fn custom_shader_instancing() {
    let pixels = render(|device, _, encoder, target| {
        draw(device, encoder, target, Mesh::from(Cuboid::default()), r#"
            struct Output { @builtin(position) clip: vec4f, @location(0) color: vec4f }
            @vertex fn vertex(@location(0) pos: vec3f, @location(3) transform: vec4f,
                              @location(4) color: vec4f) -> Output {
                return Output(vec4f(pos * transform.w + transform.xyz, 1.), color);
            }
            @fragment fn fragment(input: Output) -> @location(0) vec4f { return input.color; }
        "#, &[
            [-0.5, 0.5, 0.5, 0.5, 1., 0., 0., 1.],
            [0.5, 0.5, 0.5, 0.25, 0., 1., 0., 1.],
            [0., -0.5, 0.5, 0.75, 0., 0., 1., 1.],
        ], None);
    });
    // Check all footprints, including the empty space between instances.
    for (i, pixel) in pixels.into_iter().enumerate() {
        let expected = match (i % 64, i / 64) {
            (8..24, 8..24) => [255, 0, 0, 255],
            (44..52, 12..20) => [0, 255, 0, 255],
            (20..44, 36..60) => [0, 0, 255, 255],
            _ => [0, 0, 0, 255],
        };
        assert_eq!(pixel, expected, "pixel {i}");
    }
}

fn show_texture(
    device: &Device,
    encoder: &mut CommandEncoder,
    target: &Texture,
    image: &Texture,
    fragment: &str,
) {
    let depth = image.format() == DEPTH;
    let entries = BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, if depth {
        (texture_depth_2d(), sampler(SamplerBindingType::Comparison))
    } else {
        (texture_2d(TextureSampleType::Float { filterable: false }), sampler(SamplerBindingType::NonFiltering))
    });
    let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: None, entries: &entries,
    });
    let sampler = device.create_sampler(&SamplerDescriptor {
        compare: depth.then_some(CompareFunction::Less), ..default()
    });
    let group = device.create_bind_group(&BindGroupDescriptor {
        label: None, layout: &layout,
        entries: &[
            BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&image.create_view(&default())) },
            BindGroupEntry { binding: 1, resource: BindingResource::Sampler(&sampler) },
        ],
    });
    let vertex = r#"
        struct Output { @builtin(position) clip: vec4f, @location(0) uv: vec2f }
        @vertex fn vertex(@location(0) pos: vec3f, @location(2) uv: vec2f) -> Output {
            return Output(vec4f(pos, 1.), uv);
        }
    "#;
    draw(device, encoder, target, Mesh::from(Rectangle::new(2., 2.)),
         &format!("{vertex}{fragment}"), &[], Some(Material { layout, group }));
}

#[test]
#[ignore = "requires software Vulkan"]
fn manual_material() {
    let texels = [[255, 32, 0, 255], [16, 255, 0, 128], [0, 0, 255, 64], [255; 4]];
    let pixels = render(|device, queue, encoder, target| {
        let size = Extent3d { width: 2, height: 2, depth_or_array_layers: 1 };
        let image = texture(device, size, COLOR, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST);
        queue.write_texture(image.as_image_copy(), texels.as_flattened(),
            TexelCopyBufferLayout { bytes_per_row: Some(8), ..default() }, size);
        show_texture(device, encoder, target, &image, r#"
            @group(0) @binding(0) var image: texture_2d<f32>;
            @group(0) @binding(1) var nearest: sampler;
            @fragment fn fragment(input: Output) -> @location(0) vec4f {
                return textureSample(image, nearest, input.uv);
            }
        "#);
    });
    for (i, pixel) in pixels.into_iter().enumerate() {
        let quadrant = (i / 64 / 32) * 2 + i % 64 / 32;
        assert_eq!(pixel, texels[quadrant], "pixel {i}");
    }
}

#[test]
#[ignore = "requires software Vulkan"]
fn render_depth_to_texture() {
    let pixels = render(|device, _, encoder, target| {
        let depth = texture(device, SIZE, DEPTH, TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC);
        // Reverse Z: drawing the far quad last must not overwrite the near one.
        draw(device, encoder, &depth, Mesh::from(Rectangle::default()), r#"
            @vertex fn vertex(@location(0) pos: vec3f, @location(3) transform: vec4f)
                    -> @builtin(position) vec4f {
                return vec4f(pos * transform.w + transform.xyz, 1.);
            }
        "#, &[
            [-0.25, 0.25, 0.75, 0.5, 0., 0., 0., 0.],
            [0., 0., 0.25, 1.5, 0., 0., 0., 0.],
        ], None);
        let copy = texture(device, SIZE, DEPTH, TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING);
        encoder.copy_texture_to_texture(depth.as_image_copy(), copy.as_image_copy(), SIZE);
        // Display raw depth as in the example; alpha also checks the comparison sampler.
        show_texture(device, encoder, target, &copy, r#"
            @group(0) @binding(0) var depth: texture_depth_2d;
            @group(0) @binding(1) var compare: sampler_comparison;
            @fragment fn fragment(input: Output) -> @location(0) vec4f {
                let st = vec2i(input.uv * vec2f(textureDimensions(depth)));
                let z = textureLoad(depth, st, 0);
                return vec4f(vec3f(z), textureSampleCompare(depth, compare, input.uv, 0.5));
            }
        "#);
    });
    for (i, pixel) in pixels.into_iter().enumerate() {
        let expected = match (i % 64, i / 64) {
            (16..32, 16..32) => [191, 191, 191, 255],
            (8..56, 8..56) => [64, 64, 64, 0],
            _ => [0; 4],
        };
        assert_eq!(pixel, expected, "pixel {i}");
    }
}
