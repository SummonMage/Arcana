//! Headless equivalents of the examples' GPU operations, with real readback.
//! Run serially with `--features sky --test example_gpu -- --ignored`.
#![cfg(feature = "sky")]

use bevy::{
    app::PluginsState,
    prelude::*,
    render::{
        pipelined_rendering::PipelinedRenderingPlugin,
        renderer::{RenderDevice, RenderQueue},
        RenderPlugin,
    },
    window::ExitCondition,
    winit::WinitPlugin,
};
use std::{collections::HashSet, sync::mpsc, time::Duration};
use wgpu::{BufferUsages as B, TextureUsages as T};

fn on_gpu(run: impl FnOnce(&wgpu::Device, &wgpu::Queue)) {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin { synchronous_pipeline_compilation: true, ..default() })
            .disable::<WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    );
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let device = app.world().resource::<RenderDevice>().wgpu_device();
    let queue = app.world().resource::<RenderQueue>();
    run(device, queue);
}

fn buffer(device: &wgpu::Device, size: u64, usage: B) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None, size, usage, mapped_at_creation: false,
    })
}

// A full row is 256 bytes, satisfying texture-to-buffer alignment on all adapters.
fn image(device: &wgpu::Device, height: u32, format: wgpu::TextureFormat, usage: T) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: 64, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | T::COPY_SRC,
        view_formats: &[],
    })
}

fn read(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut commands: wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    extra: Option<&wgpu::Buffer>,
) -> Vec<u32> {
    let bytes = texture.height() as u64 * 256;
    let dst = buffer(device, bytes + extra.map_or(0, |b| b.size()), B::MAP_READ | B::COPY_DST);
    commands.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &dst,
            layout: wgpu::TexelCopyBufferLayout { bytes_per_row: Some(256), ..default() },
        },
        texture.size(),
    );
    if let Some(extra) = extra {
        commands.copy_buffer_to_buffer(extra, 0, &dst, bytes, extra.size());
    }
    let index = queue.submit([commands.finish()]);
    let (tx, rx) = mpsc::channel();
    let slice = dst.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(index), timeout: Some(Duration::from_secs(30)),
    }).unwrap();
    rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap().chunks_exact(4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap())).collect();
    dst.unmap();
    data
}

fn compute(device: &wgpu::Device, source: &str) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None, source: wgpu::ShaderSource::Wgsl(source.into()),
        }),
        entry_point: Some("main"),
        compilation_options: default(),
        cache: None,
    })
}

fn dispatch(
    device: &wgpu::Device,
    pipeline: &wgpu::ComputePipeline,
    input: wgpu::BindingResource,
    output: &wgpu::Texture,
) -> wgpu::CommandEncoder {
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None, layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: input },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&output.create_view(&default())),
            },
        ],
    });
    let mut commands = device.create_command_encoder(&default());
    {
        let mut pass = commands.begin_compute_pass(&default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(8, output.height(), 1);
    }
    commands
}

#[test]
#[ignore = "requires Vulkan"]
fn gpu_readback() {
    on_gpu(|device, queue| {
        let pipeline = compute(device, r#"
            @group(0) @binding(0) var<storage, read_write> values: array<u32>;
            @group(0) @binding(1) var pixels: texture_storage_2d<r32uint, write>;
            @compute @workgroup_size(8)
            fn main(@builtin(global_invocation_id) p: vec3u) {
                values[p.x] += 1u;
                textureStore(pixels, p.xy, vec4u(values[p.x]));
            }"#);
        let storage = buffer(device, 256, B::STORAGE | B::COPY_SRC | B::COPY_DST);
        let initial: Vec<_> = (0u32..64).flat_map(u32::to_le_bytes).collect();
        queue.write_buffer(&storage, 0, &initial);
        let target = image(device, 1, wgpu::TextureFormat::R32Uint, T::STORAGE_BINDING);
        for frame in 1..=3 {
            let commands = dispatch(device, &pipeline, storage.as_entire_binding(), &target);
            let data = read(device, queue, commands, &target, Some(&storage));
            assert_eq!(&data[..64], &data[64..]);
            assert!(data[..64].iter().copied().eq(frame..frame + 64));
        }
    });
}

#[test]
#[ignore = "requires Vulkan"]
fn compute_shader_game_of_life() {
    on_gpu(|device, queue| {
        let pipeline = compute(device, r#"
            @group(0) @binding(0) var grid: texture_2d<u32>;
            @group(0) @binding(1) var next_grid: texture_storage_2d<r32uint, write>;
            @compute @workgroup_size(8)
            fn main(@builtin(global_invocation_id) p: vec3u) {
                let cell = vec2i(p.xy);
                var count = 0u;
                for (var y = -1; y <= 1; y++) {
                    for (var x = -1; x <= 1; x++) {
                        if x != 0 || y != 0 {
                            count += textureLoad(grid, cell + vec2i(x, y), 0).x;
                        }
                    }
                }
                let alive = textureLoad(grid, cell, 0).x == 1u;
                let born = count == 3u || (count == 2u && alive);
                textureStore(next_grid, cell, vec4u(select(0u, 1u, born)));
            }"#);
        let [mut a, mut b] = std::array::from_fn(|_| {
            image(device, 16, wgpu::TextureFormat::R32Uint, T::TEXTURE_BINDING | T::STORAGE_BINDING | T::COPY_DST)
        });
        let mut pixels = vec![0u8; 256 * 16];
        for i in [7 * 64 + 31, 7 * 64 + 32, 7 * 64 + 33, 9 * 64 + 20] {
            pixels[4 * i] = 1;
        }
        queue.write_texture(a.as_image_copy(), &pixels,
            wgpu::TexelCopyBufferLayout { bytes_per_row: Some(256), ..default() }, a.size());
        for generation in 1..=4 {
            let input = a.create_view(&default());
            let commands = dispatch(device, &pipeline, wgpu::BindingResource::TextureView(&input), &b);
            let cells = read(device, queue, commands, &b, None);
            let live: Vec<_> = cells.iter().enumerate().filter(|(_, v)| **v != 0)
                .map(|(i, _)| (i % 64, i / 64)).collect();
            if generation % 2 == 1 {
                assert_eq!(live, [(32, 6), (32, 7), (32, 8)]);
            } else {
                assert_eq!(live, [(31, 7), (32, 7), (33, 7)]);
            }
            std::mem::swap(&mut a, &mut b);
        }
    });
}

fn render(device: &wgpu::Device, queue: &wgpu::Queue, fragment: &str, constants: &[(&str, f64)]) -> Vec<u32> {
    draw(device, queue, fragment, constants, &[])
}

fn draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    fragment: &str,
    constants: &[(&str, f64)],
    entries: &[wgpu::BindGroupEntry<'_>],
) -> Vec<u32> {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(format!(r#"
            @vertex fn vertex(@builtin(vertex_index) id: u32) -> @builtin(position) vec4f {{
                return vec4f(f32(id & 1u) * 4. - 1., f32(id >> 1u) * 4. - 1., 0., 1.);
            }}
            {fragment}
        "#).into()),
    });
    let target = image(device, 1, wgpu::TextureFormat::Rgba8Unorm, T::RENDER_ATTACHMENT);
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vertex"), buffers: &[], compilation_options: default() },
        primitive: default(), depth_stencil: None, multisample: default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader, entry_point: Some("fragment"),
            compilation_options: wgpu::PipelineCompilationOptions { constants, ..default() },
            targets: &[Some(target.format().into())],
        }),
        multiview_mask: None, cache: None,
    });
    let mut commands = device.create_command_encoder(&default());
    {
        let mut pass = commands.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.create_view(&default()), depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..default()
        });
        pass.set_pipeline(&pipeline);
        if !entries.is_empty() {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries,
            });
            pass.set_bind_group(0, &group, &[]);
        }
        pass.draw(0..3, 0..1);
    }
    read(device, queue, commands, &target, None)
}

fn bevy_checkout() -> std::path::PathBuf {
    std::env::var_os("BEVY_ROOT").map(Into::into).unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bevy")
    })
}

#[test]
#[ignore = "requires the upstream probe shader and a render adapter"]
fn light_probe_blending() {
    // Run the actual upstream weight calculation over the overlap between
    // rooms. Two 2.5-unit probes, 2 units apart, with a 0.2 local falloff.
    let source = std::fs::read_to_string(
        bevy_checkout().join("crates/bevy_pbr/src/light_probe.wesl"),
    ).unwrap();
    let start = source.find("let falloff = max(light_probe.falloff").unwrap();
    let end = source[start..].find("if (weight == 0.0)").unwrap() + start;
    let shader = format!(r#"
        struct Probe {{ falloff: vec3f }}
        fn influence(probe_space_pos: vec3f) -> f32 {{
            let light_probe = Probe(vec3f(0.2));
            {}
            return weight;
        }}
        @fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {{
            let x = (p.x - 32.) / 64.;
            let a = influence(vec3f((x + 1.) / 2.5, 0., 0.));
            let b = influence(vec3f((x - 1.) / 2.5, 0., 0.));
            return vec4f(a, b, influence(vec3f(x / 2.5, 0.45, 0.)), a + b);
        }}
    "#, &source[start..end]);
    on_gpu(|device, queue| {
        let colors = render(device, queue, &shader, &[]);
        assert_eq!(colors.len(), 64);
        for (column, color) in colors.iter().enumerate() {
            let [left, right, edge, alpha] = color.to_le_bytes();
            let x = (column as f32 + 0.5) / 64. - 0.5;
            let expected = ((x + 0.25) * 2.).clamp(0., 1.) * 255.;
            assert!(right.abs_diff(expected.round() as u8) <= 1);
            assert!(left.abs_diff((255. - expected).round() as u8) <= 1);
            assert_eq!((edge, alpha), (64, 255));
        }
    });
}

#[test]
#[ignore = "requires upstream bunny volume and a render adapter"]
fn fog_volumes() {
    use bevy::image::{CompressedImageFormats, ImageType};
    let encoded = std::fs::read(bevy_checkout().join("assets/volumes/bunny.ktx2")).unwrap();
    let fog = Image::from_buffer(&encoded, ImageType::Extension("ktx2"),
        CompressedImageFormats::NONE, false, default(), default()).unwrap();
    let desc = &fog.texture_descriptor;
    assert_eq!(desc.dimension, wgpu::TextureDimension::D3);
    assert_eq!(desc.format, wgpu::TextureFormat::R32Float);
    let side = desc.size.width;
    assert_eq!((side, side), (desc.size.height, desc.size.depth_or_array_layers));
    let density = fog.data.as_ref().unwrap();
    let shader = format!(r#"
        @group(0) @binding(0) var volume: texture_3d<f32>;
        @fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {{
            let n = textureDimensions(volume).x;
            let x = u32(p.x) * n / 64u;
            var optical_depth = 0.;
            for (var z=0u; z<n; z++) {{
                optical_depth += textureLoad(volume, vec3u(x, n / 2u, z), 0).r;
            }}
            let t = exp(-optical_depth * {:.1} / f32(n));
            return vec4f(t, t*t, 1. - t, 1.);
        }}
    "#, 5.0);
    on_gpu(|device, queue| {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: desc.size, mip_level_count: 1, sample_count: 1,
            dimension: desc.dimension, format: desc.format,
            usage: T::TEXTURE_BINDING | T::COPY_DST, view_formats: &[],
        });
        queue.write_texture(texture.as_image_copy(), density, wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(side * 4), rows_per_image: Some(side),
        }, desc.size);
        let view = texture.create_view(&default());
        let colors = draw(device, queue, &shader, &[], &[wgpu::BindGroupEntry {
            binding: 0, resource: wgpu::BindingResource::TextureView(&view),
        }]);
        let mut occupied = 0;
        for (column, color) in colors.iter().enumerate() {
            let x = column as u32 * side / 64;
            let sum: f32 = (0..side).map(|z| {
                let offset = ((z * side + side / 2) * side + x) as usize * 4;
                f32::from_le_bytes(density[offset..offset + 4].try_into().unwrap())
            }).sum();
            let t = (-5. * sum / side as f32).exp();
            for (actual, expected) in color.to_le_bytes().into_iter().zip([t, t*t, 1.-t, 1.]) {
                assert!(actual.abs_diff((expected * 255.).round() as u8) <= 1);
            }
            occupied += usize::from(sum > 0.);
        }
        assert!((1..64).contains(&occupied));
    });
}

// Sample a nonuniform strip rather than a solid texture, so wrong UVs, channel
// order, ignored alpha and the 3D shader's extra multiplier are distinguishable.
fn material_pixels(multiplier: f32) {
    on_gpu(|device, queue| {
        let texture = image(device, 1, wgpu::TextureFormat::Rgba8Unorm, T::TEXTURE_BINDING | T::COPY_DST);
        let pixels: Vec<u8> = (0..64u8).flat_map(|x| [4 * x, 252 - 4 * x, 240, 192]).collect();
        queue.write_texture(texture.as_image_copy(), &pixels, wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(256), rows_per_image: None,
        }, texture.size());
        let view = texture.create_view(&default());
        let sampler = device.create_sampler(&default());
        let uniform = buffer(device, 16, B::UNIFORM | B::COPY_DST);
        let shader = r#"
            @group(0) @binding(0) var<uniform> tint: vec4f;
            @group(0) @binding(1) var tex: texture_2d<f32>;
            @group(0) @binding(2) var linear_sampler: sampler;
            override alpha: f32 = 1.;
            @fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {
                let uv = p.xy / vec2f(textureDimensions(tex));
                return tint * textureSample(tex, linear_sampler, uv) * vec4f(1., 1., 1., alpha);
            }
        "#;
        for tint in [[1., 0., 0., 1.], [0.5f32, 1., 0.25, 0.5]] {
            queue.write_buffer(&uniform, 0, &tint.map(f32::to_le_bytes).concat());
            let colors = draw(device, queue, shader, &[("alpha", multiplier.into())], &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
            ]);
            assert_eq!(colors.len(), 64);
            for (color, texel) in colors.iter().zip(pixels.chunks_exact(4)) {
                let mut expected = [0u8; 4];
                for i in 0..4 {
                    let alpha = if i == 3 { multiplier } else { 1. };
                    expected[i] = (texel[i] as f32 * tint[i] * alpha).round() as u8;
                }
                assert_eq!(color.to_le_bytes(), expected);
            }
        }
    });
}

#[test]
#[ignore = "requires a GPU adapter"]
fn shader_material() {
    // custom_material_import.wesl halves alpha after tinting.
    material_pixels(0.5);
}

#[test]
#[ignore = "requires a GPU adapter"]
fn shader_material_2d() {
    material_pixels(1.);
}

#[test]
#[ignore = "requires a GPU adapter"]
fn storage_buffer() {
    use bevy::mesh::MeshTag;
    on_gpu(|device, queue| {
        let tags: Vec<_> = (0..64).map(|i| MeshTag::new(i % 5)).collect();
        let indices = buffer(device, 256, B::STORAGE | B::COPY_DST);
        let colors = buffer(device, 5 * 16, B::STORAGE | B::COPY_DST);
        let bytes: Vec<_> = tags.iter().flat_map(|tag| tag.value.to_le_bytes()).collect();
        queue.write_buffer(&indices, 0, &bytes);
        for seconds in [0., 0.25f32, 1.] {
            let values: Vec<_> = (0..5).map(|i| {
                let t = seconds * 5. + i as f32;
                [t.sin() / 2. + 0.5, (t + 2.).sin() / 2. + 0.5, (t + 4.).sin() / 2. + 0.5, 1.]
            }).collect();
            let bytes: Vec<_> = values.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
            queue.write_buffer(&colors, 0, &bytes);
            let pixels = draw(device, queue, r#"
                @group(0) @binding(0) var<storage,read> tags: array<u32>;
                @group(0) @binding(1) var<storage,read> colors: array<vec4f>;
                @fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {
                    return colors[tags[u32(p.x)]];
                }
            "#, &[], &[
                wgpu::BindGroupEntry { binding: 0, resource: indices.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: colors.as_entire_binding() },
            ]);
            assert_eq!(pixels.len(), tags.len());
            for (i, word) in pixels.iter().enumerate() {
                let expected = values[i % 5].map(|v| (v * 255.).round() as u8);
                assert_eq!(word.to_le_bytes(), expected);
            }
        }
    });
}

#[test]
#[ignore = "requires a GPU adapter"]
fn array_texture() {
    use bevy::mesh::MeshTag;
    on_gpu(|device, queue| {
        let layers = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 4 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: T::COPY_DST | T::TEXTURE_BINDING, view_formats: &[],
        });
        let palette = [[255u8,0,0,255], [0,255,0,255], [0,0,255,255], [50,120,217,255]];
        queue.write_texture(layers.as_image_copy(), &palette.concat(), wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1),
        }, layers.size());
        let view = layers.create_view(&default());
        let tags = buffer(device, 16, B::STORAGE | B::COPY_DST);
        let mut selectors = [0,1,2,3].map(MeshTag::new);
        let mut timer = Timer::from_seconds(1.5, TimerMode::Repeating);
        for step in 0..=8 {
            if step != 0 && timer.tick(Duration::from_millis(750)).just_finished() {
                for tag in &mut selectors {
                    tag.value = (tag.value + 1) % 4;
                }
            }
            let bytes: Vec<_> = selectors.iter().flat_map(|tag| tag.value.to_le_bytes()).collect();
            queue.write_buffer(&tags, 0, &bytes);
            let pixels = draw(device, queue, r#"
                @group(0) @binding(0) var layers: texture_2d_array<f32>;
                @group(0) @binding(1) var<storage,read> tags: array<u32>;
                @fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {
                    return textureLoad(layers, vec2i(0), i32(tags[u32(p.x) / 16u]), 0);
                }
            "#, &[], &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: tags.as_entire_binding() },
            ]);
            assert_eq!(pixels.len(), 64);
            for (x, word) in pixels.iter().enumerate() {
                assert_eq!(word.to_le_bytes(), palette[(x / 16 + step / 2) % 4]);
            }
        }
    });
}

#[test]
#[ignore = "requires Vulkan"]
fn pipeline_constants() {
    on_gpu(|device, queue| {
        for levels in [2usize, 4, 8] {
            let pixels = render(device, queue, r#"
                override LEVELS: f32 = 4.;
                @fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {
                    let t = floor(p.x / 64. * LEVELS) / LEVELS;
                    return vec4f(t, t * 0.4, 1. - t, 1.);
                }"#, &[("LEVELS", levels as f64)]);
            assert_eq!(pixels.iter().collect::<HashSet<_>>().len(), levels);
            for (i, pixel) in pixels.iter().enumerate() {
                let t = (i * levels / 64) as f32 / levels as f32;
                let [red, green, blue, alpha] = pixel.to_le_bytes();
                assert_eq!(alpha, 255);
                assert!((red as f32 - 255. * t).abs() <= 1.);
                assert!((green as f32 - 102. * t).abs() <= 1.);
                assert!((blue as f32 - 255. * (1. - t)).abs() <= 1.);
            }
        }
    });
}

#[test]
#[ignore = "requires Vulkan"]
fn shader_defs() {
    use bevy::shader::{Shader, ShaderCache, ShaderCacheSource, ShaderDefVal};
    let mut cache = ShaderCache::new((), |_, source, _| match source {
        ShaderCacheSource::Wgsl(code) => Ok(code),
        _ => panic!("expected resolved WGSL"),
    });
    let id = bevy::asset::AssetId::<Shader>::default();
    cache.set_shader(id, Shader::from_wesl(r#"
        @fragment fn fragment() -> @location(0) vec4f {
            @if(IS_RED) return vec4f(1., 0., 0., 1.);
            @else return vec4f(0., 0., 1., 1.);
        }
    "#, "test/definitions.wesl"));
    on_gpu(|device, queue| {
        for red in [false, true, false] {
            let code = cache.get(usize::from(red), id, &[ShaderDefVal::Bool("IS_RED".into(), red)]).unwrap();
            let pixels = render(device, queue, &code, &[]);
            let color = if red { [255, 0, 0, 255] } else { [0, 0, 255, 255] };
            assert!(pixels.iter().all(|p| p.to_le_bytes() == color));
        }
    });
}

#[test]
#[ignore = "requires Vulkan"]
fn animate_shader() {
    on_gpu(|device, queue| {
        let mut time = Time::<Virtual>::default();
        let mut samples = HashSet::new();
        for _ in 0..4 {
            let seconds = time.elapsed_secs();
            let pixels = render(device, queue, r#"
                override seconds: f32;
                @fragment fn fragment(@builtin(position) pos: vec4f) -> @location(0) vec4f {
                    let uv = vec2f(pos.x / 64., pos.y);
                    let phase = seconds + (uv.x + uv.y) * 5.;
                    return vec4f(0.5 + 0.5 * cos(phase + vec3f(0., 2., 4.)), 1.);
                }"#, &[("seconds", f64::from(seconds))]);
            for (i, pixel) in pixels.iter().enumerate() {
                let phase = seconds + ((i as f32 + 0.5) / 64. + 0.5) * 5.;
                for (v, delta) in pixel.to_le_bytes().into_iter().zip([0., 2., 4.]) {
                    assert!((v as f32 - 127.5 * (1. + (phase + delta).cos())).abs() <= 1.);
                }
            }
            assert!(samples.insert(pixels));
            time.advance_by(Duration::from_millis(250));
        }
    });
}

#[test]
#[ignore = "requires Vulkan"]
fn compute_mesh() {
    // Reserve space on either side of the mesh as if sharing a mesh allocator
    // slab. Generate six outward-facing quads and prove adjacent data survives.
    on_gpu(|device, queue| {
        let pipeline = compute(device, r#"
            @group(0) @binding(0) var<storage, read_write> vertices: array<vec4f>;
            @group(0) @binding(1) var indices: texture_storage_2d<r32uint, write>;
            @compute @workgroup_size(8)
            fn main(@builtin(global_invocation_id) invocation: vec3u) {
                let f = invocation.x;
                if f >= 6u { return; }
                let basis = array(vec3f(1., 0., 0.), vec3f(0., 1., 0.), vec3f(0., 0., 1.));
                let n = basis[f / 2u] * select(-1., 1., f % 2u == 0u);
                let tangent = basis[(f / 2u + 1u) % 3u];
                let bitangent = cross(n, tangent);
                for (var i = 0u; i < 4u; i++) {
                    let uv = vec2f(f32(i & 1u), f32(i >> 1u));
                    let corner = uv * 2. - 1.;
                    let pos = 1.5 * (n + corner.x * tangent + corner.y * bitangent);
                    let j = 2u + 2u * (4u * f + i);
                    vertices[j] = vec4f(pos, uv.x);
                    vertices[j + 1u] = vec4f(n, uv.y);
                }
                let order = array(0u, 1u, 2u, 2u, 1u, 3u);
                for (var i = 0u; i < 6u; i++) {
                    textureStore(indices, vec2u(8u + 6u * f + i, 0u), vec4u(4u * f + order[i]));
                }
            }"#);
        let storage = buffer(device, 26 * 32, B::VERTEX | B::STORAGE | B::COPY_SRC | B::COPY_DST);
        queue.write_buffer(&storage, 0, &[0xff; 26 * 32]);
        let target = image(device, 1, wgpu::TextureFormat::R32Uint, T::STORAGE_BINDING);
        let commands = dispatch(device, &pipeline, storage.as_entire_binding(), &target);
        let data = read(device, queue, commands, &target, Some(&storage));
        let (indices, vertices) = data.split_at(64);
        assert!(vertices[..8].iter().chain(&vertices[25 * 8..]).all(|v| *v == u32::MAX));
        assert!(indices[..8].iter().chain(&indices[44..]).all(|i| *i == 0));
        let vertex = |i: u32| {
            assert!(i < 24);
            let start = (i as usize + 1) * 8;
            let attr: [f32; 8] = std::array::from_fn(|j| f32::from_bits(vertices[start + j]));
            let p = Vec3::from_slice(&attr);
            let n = Vec3::from_slice(&attr[4..]);
            assert_eq!(p.abs(), Vec3::splat(1.5));
            assert_eq!(p.dot(n), 1.5);
            assert_eq!([attr[3], attr[7]], [(i % 2) as f32, ((i / 2) % 2) as f32]);
            (p, n)
        };
        let mut faces = HashSet::new();
        for tri in indices[8..44].chunks_exact(3) {
            let (a, normal) = vertex(tri[0]);
            let b = vertex(tri[1]).0;
            let c = vertex(tri[2]).0;
            assert_eq!((b - a).cross(c - a), normal * 9.);
            faces.insert(normal.as_ivec3());
        }
        assert_eq!(faces.len(), 6);
    });
}
