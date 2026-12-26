//! Offscreen shader coverage for Bevy's examples/3d/blur.rs. The pinned Bevy
//! version predates BlurRegionCamera, so drive the upstream passes with wgpu.

use bevy::{prelude::default, tasks::block_on};
use std::{path::PathBuf, sync::mpsc, time::Duration};
use wgpu::{util::DeviceExt, *};

const SIDE: u32 = 256;
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

fn blur_shader() -> String {
    let root = std::env::var_os("BEVY_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../bevy"));
    let read = |path: &str| {
        let path = root.join("crates").join(path);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("{}: {err} (set BEVY_ROOT)", path.display()))
    };

    // Resolve the two WESL imports and specialize the uniform to a single
    // region. The entry points, kernels and rounded mask are upstream WGSL.
    let mut source = read("bevy_core_pipeline/src/fullscreen_vertex_shader.wesl");
    let ui = read("bevy_ui_render/src/ui.wesl");
    for name in ["select_corner_radius", "distance_to_ellipse_approx", "sd_rounded_box"] {
        let function = &ui[ui.find(&format!("fn {name}(")).unwrap()..];
        source.push_str(&function[..function.find("\n}").unwrap() + 2]);
        source.push('\n');
    }
    for line in read("bevy_ui_render/src/blur.wesl").lines() {
        if !line.starts_with("import ") {
            source.push_str(&line.replace("constants::MAX_BLUR_REGIONS_COUNT", "1"));
            source.push('\n');
        }
    }
    source
}

fn render(
    device: &Device,
    queue: &Queue,
    shader: &ShaderModule,
    input: &[u8],
    algorithm: &str,
    params: [f32; 2],
) -> Vec<u8> {
    let size = Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 };
    let texture = |usage| device.create_texture(&TextureDescriptor {
        label: None, size, format: FORMAT, usage, mip_level_count: 1, sample_count: 1,
        dimension: TextureDimension::D2, view_formats: &[],
    });
    let original = texture(TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING);
    let temp = texture(TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING);
    let output = texture(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC);
    let layout = TexelCopyBufferLayout { bytes_per_row: Some(SIDE * 4), ..default() };
    queue.write_texture(original.as_image_copy(), input, layout, size);
    let sampler = device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, ..default()
    });

    // BlurRegionUniform: params, region count padded to vec4 alignment,
    // min/max x and y, then four x and four y radii as in the demo's panel.
    let mut uniform = [0_f32; 20];
    uniform[..2].copy_from_slice(&params);
    uniform[8..12].copy_from_slice(&[24., 232., 24., 232.]);
    uniform[12..].fill(36.);
    let mut bytes = uniform.map(f32::to_le_bytes);
    bytes[4] = 1_u32.to_le_bytes();
    let regions = device.create_buffer_init(&util::BufferInitDescriptor {
        label: None, contents: bytes.as_flattened(), usage: BufferUsages::UNIFORM,
    });
    let mut commands = device.create_command_encoder(&default());
    for (axis, src, dst) in [("horizontal", &original, &temp), ("vertical", &temp, &output)] {
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: None, layout: None,
            vertex: VertexState {
                module: shader, entry_point: Some("fullscreen_vertex_shader"),
                buffers: &[], compilation_options: default(),
            },
            fragment: Some(FragmentState {
                module: shader, entry_point: Some(&format!("{algorithm}_{axis}")),
                targets: &[Some(FORMAT.into())], compilation_options: default(),
            }),
            primitive: default(), depth_stencil: None, multisample: default(),
            multiview_mask: None, cache: None,
        });
        let group = device.create_bind_group(&BindGroupDescriptor {
            label: None, layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&src.create_view(&default())) },
                BindGroupEntry { binding: 1, resource: BindingResource::Sampler(&sampler) },
                BindGroupEntry { binding: 2, resource: regions.as_entire_binding() },
            ],
        });
        let view = dst.create_view(&default());
        let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &view, depth_slice: None, resolve_target: None,
                ops: Operations { load: LoadOp::Clear(Color::BLACK), store: StoreOp::Store },
            })],
            ..default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    let buffer = device.create_buffer(&BufferDescriptor {
        label: None, size: input.len() as u64, mapped_at_creation: false,
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
    });
    commands.copy_texture_to_buffer(
        output.as_image_copy(), TexelCopyBufferInfo { buffer: &buffer, layout }, size,
    );
    let index = queue.submit([commands.finish()]);
    let (tx, rx) = mpsc::channel();
    buffer.slice(..).map_async(MapMode::Read, move |result| tx.send(result).unwrap());
    device.poll(PollType::Wait {
        submission_index: Some(index), timeout: Some(Duration::from_secs(30)),
    }).unwrap();
    rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    let pixels = buffer.slice(..).get_mapped_range().unwrap().to_vec();
    buffer.unmap();
    pixels
}

#[test]
#[ignore = "requires the upstream Bevy checkout and a Vulkan fallback adapter"]
fn blur() {
    let instance = Instance::new(InstanceDescriptor {
        backends: Backends::VULKAN,
        ..InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on(instance.request_adapter(&RequestAdapterOptions {
        force_fallback_adapter: std::env::var_os("ARCANA_TEST_HARDWARE").is_none(), ..default()
    })).unwrap();
    let (device, queue) = block_on(adapter.request_device(&default())).unwrap();
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("bevy_ui_render/blur.wesl"),
        source: ShaderSource::Wgsl(blur_shader().into()),
    });

    // Orthogonal step edges isolate the two passes. The blue impulse sits
    // inside the rectangular bounds but outside the rounded corner.
    let mut input = Vec::new();
    for y in 0..SIDE {
        for x in 0..SIDE {
            input.extend_from_slice(&[
                255 * u8::from(x >= 128), 255 * u8::from(y >= 128),
                255 * u8::from((x, y) == (25, 25)), 255,
            ]);
        }
    }
    // BlurDemoState defaults: Gaussian CoC and sigma multiplier, then box
    // radius and spacing. The latter averages 17 samples two pixels apart.
    let gaussian = render(&device, &queue, &shader, &input, "gaussian", [100., 0.25]);
    let box_blur = render(&device, &queue, &shader, &input, "box", [8., 2.]);
    let pixel = |image: &[u8], x: usize, y: usize| -> [u8; 4] {
        let start = (y * SIDE as usize + x) * 4;
        image[start..start + 4].try_into().unwrap()
    };
    for image in [&gaussian, &box_blur] {
        for (x, y) in [(25, 25), (127, 10), (10, 127)] {
            assert_eq!(pixel(image, x, y), pixel(&input, x, y));
        }
        let [red, green, _, _] = pixel(image, 127, 127);
        assert!((115..128).contains(&red) && red.abs_diff(green) <= 1);
    }
    // At 16 pixels from the edge exactly one box tap crosses it; at 17
    // none do. The wider Gaussian still contributes beyond that cutoff.
    assert_eq!(pixel(&box_blur, 112, 112), [15, 15, 0, 255]);
    assert_eq!(pixel(&box_blur, 111, 111), [0, 0, 0, 255]);
    let [r, g, _, _] = pixel(&gaussian, 111, 111);
    assert!((45..65).contains(&r) && r.abs_diff(g) <= 1, "tail: {r}, {g}");
}
