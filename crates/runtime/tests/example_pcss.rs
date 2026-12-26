//! Offscreen directional contact hardening from Bevy's examples/3d/pcss.rs.
//! Replace the scene with a single straight blocker edge so the penumbra can
//! be measured independently of camera projection, tonemapping and TAA.

use bevy::{prelude::default, tasks::block_on};
use std::{path::PathBuf, sync::mpsc, time::Duration};
use wgpu::*;

const SIDE: u32 = 1024;

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let start = source
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("missing {name}"));
    let body = &source[start..];
    &body[..body.find("\n}").unwrap() + 2]
}

fn pcss_shader() -> String {
    let root = std::env::var_os("BEVY_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../bevy"));
    let read = |path: &str| {
        let path = root.join(path);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("{}: {err} (set BEVY_ROOT)", path.display()))
    };
    let sampling = read("crates/bevy_pbr/src/render/shadow_sampling.wesl");
    let utils = read("crates/bevy_pbr/src/render/utils.wesl");
    let maths = read("crates/bevy_render/src/maths.wesl");
    let example = read("examples/3d/pcss.rs");

    // Resolve WESL imports and select the native array-texture, PCSS samplers
    // enabled, non-temporal branches. Keep the upstream search and filter math.
    let mut source = String::from(
        r#"
        @group(0) @binding(0) var directional_shadow_textures: texture_depth_2d_array;
        @group(0) @binding(1) var linear_sampler: sampler;
        @group(0) @binding(2) var shadow_textures_comparison_sampler: sampler_comparison;
        @group(0) @binding(3) var<storage, read_write> profile: array<vec4f>;
    "#,
    );
    for (text, prefix) in [
        (&maths, "const PI:"),
        (&example, "const LIGHT_RADIUS:"),
        (&utils, "const SPIRAL_OFFSET_"),
    ] {
        for line in text.lines().filter(|line| line.starts_with(prefix)) {
            source.push_str(line);
            source.push('\n');
        }
    }
    let points = &sampling[sampling.find("const D3D_SAMPLE_POINT_POSITIONS:").unwrap()..];
    source.push_str(&points[..points.find(';').unwrap() + 1]);
    source.push_str(function(&utils, "interleaved_gradient_noise"));
    for name in [
        "map",
        "random_rotation_matrix",
        "calculate_uv_offset_scale_jimenez_fourteen",
        "sample_shadow_map_jimenez_fourteen",
        "search_for_blockers_in_shadow_map",
    ] {
        source.push_str(function(&sampling, name));
    }
    for name in [
        "sample_shadow_map_hardware",
        "search_for_blockers_in_shadow_map_hardware",
        "sample_shadow_map_pcss",
    ] {
        let (prefix, branches) = function(&sampling, name).split_once("@if(").unwrap();
        source.push_str(prefix);
        // The blocker lookup nests its array choice under !WEBGL2 and
        // PCSS_SAMPLERS_AVAILABLE. All three selected arms end in a return.
        let (_, choice) = branches.split_once("@else").unwrap();
        let arm = if name == "search_for_blockers_in_shadow_map_hardware" {
            choice.split_once("@else").unwrap().1
        } else {
            choice
        };
        source.push_str(arm.split_once('}').unwrap().0);
        source.push_str("}\n");
    }
    source.push_str(
        r#"
        // Radius 10 / 0.02 world units per texel = 500 texels, so even
        // the outer spiral and blocker taps near the edge fit in this map.
        const TEXEL_SIZE = 0.02;
        const CONTACT = 0.68;
        const DISTANT = 0.36;

        @compute @workgroup_size(64)
        fn main(@builtin(global_invocation_id) id: vec3u) {
            let dimensions = vec2f(textureDimensions(directional_shadow_textures));
            let xy = vec2f(f32(id.x) + 0.5, dimensions.y * 0.5);
            let uv = xy / dimensions;
            let raw = textureLoad(directional_shadow_textures, vec2i(xy), 0, 0);
            let hard = sample_shadow_map_hardware(uv, DISTANT, 0);
            // Average different screen-space spiral rotations along the edge.
            // Reverse Z: both receivers lie behind the blocker at depth 0.75.
            var soft = vec2f(0.0);
            for (var y = 0u; y < 64u; y++) {
                let frag = vec2f(xy.x, f32(y) + 0.5);
                soft.x += sample_shadow_map_pcss(uv, CONTACT, 0, frag, TEXEL_SIZE, LIGHT_RADIUS);
                soft.y += sample_shadow_map_pcss(uv, DISTANT, 0, frag, TEXEL_SIZE, LIGHT_RADIUS);
            }
            profile[id.x] = vec4f(raw, hard, soft / 64.0);
        }
    "#,
    );
    source
        .replace("view_bindings::globals.frame_count", "1u")
        .replace("view_bindings::", "")
        .replace("utils::", "")
}

fn render_blocker(device: &Device, encoder: &mut CommandEncoder) -> Texture {
    let depth = device.create_texture(&TextureDescriptor {
        label: None,
        size: Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        },
        dimension: TextureDimension::D2,
        format: TextureFormat::Depth32Float,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        mip_level_count: 1,
        sample_count: 1,
        view_formats: &[],
    });
    let module = device.create_shader_module(ShaderModuleDescriptor {
        label: None,
        source: ShaderSource::Wgsl(
            r#"
            @vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
                let p = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
                return vec4f(p[i], 0.75, 1.0);
            }
        "#
            .into(),
        ),
    });
    let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: VertexState {
            module: &module,
            entry_point: Some("vertex"),
            compilation_options: default(),
            buffers: &[],
        },
        primitive: default(),
        depth_stencil: Some(DepthStencilState {
            format: depth.format(),
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: default(),
            bias: default(),
        }),
        multisample: default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    });
    let view = depth.create_view(&default());
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
            view: &view,
            depth_ops: Some(Operations {
                load: LoadOp::Clear(0.),
                store: StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        ..default()
    });
    pass.set_pipeline(&pipeline);
    pass.set_scissor_rect(0, 0, SIDE / 2, SIDE);
    pass.draw(0..3, 0..1);
    depth
}

#[test]
#[ignore = "requires software Vulkan and a Bevy checkout (BEVY_ROOT or ../bevy)"]
fn pcss() {
    let instance = Instance::new(InstanceDescriptor {
        backends: Backends::VULKAN,
        ..InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on(instance.request_adapter(&RequestAdapterOptions {
        force_fallback_adapter: std::env::var_os("ARCANA_TEST_HARDWARE").is_none(),
        ..default()
    }))
    .expect("Vulkan adapter");
    assert_eq!(adapter.get_info().device_type == DeviceType::Cpu,
               std::env::var_os("ARCANA_TEST_HARDWARE").is_none());
    let (device, queue) = block_on(adapter.request_device(&default())).unwrap();
    let mut encoder = device.create_command_encoder(&default());
    let depth = render_blocker(&device, &mut encoder);
    let view = depth.create_view(&TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    let sampler = |compare| {
        device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            compare,
            ..default()
        })
    };
    let linear = sampler(None);
    let comparison = sampler(Some(CompareFunction::GreaterEqual));
    let size = u64::from(SIDE) * 16;
    let buffer = |usage| {
        device.create_buffer(&BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let output = buffer(BufferUsages::STORAGE | BufferUsages::COPY_SRC);
    let staging = buffer(BufferUsages::COPY_DST | BufferUsages::MAP_READ);
    let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &device.create_shader_module(ShaderModuleDescriptor {
            label: None,
            source: ShaderSource::Wgsl(pcss_shader().into()),
        }),
        entry_point: Some("main"),
        compilation_options: default(),
        cache: None,
    });
    let bindings = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(&linear),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(&comparison),
            },
            BindGroupEntry {
                binding: 3,
                resource: output.as_entire_binding(),
            },
        ],
    });
    {
        let mut pass = encoder.begin_compute_pass(&default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(SIDE / 64, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &staging, 0, size);
    let index = queue.submit([encoder.finish()]);
    let slice = staging.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(MapMode::Read, move |result| tx.send(result).unwrap());
    device
        .poll(PollType::Wait {
            submission_index: Some(index),
            timeout: Some(Duration::from_secs(30)),
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();

    let mut widths = [0; 2];
    let mapped = slice.get_mapped_range().unwrap();
    for (x, bytes) in mapped.chunks_exact(16).enumerate() {
        let [raw, hard, contact, distant] = std::array::from_fn(|i| {
            f32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap())
        });
        let left = x < SIDE as usize / 2;
        assert_eq!(raw, if left { 0.75 } else { 0.0 }, "shadow depth at {x}");
        assert_eq!(hard, if left { 0.0 } else { 1.0 }, "hard edge at {x}");
        for (width, visibility) in widths.iter_mut().zip([contact, distant]) {
            assert!(
                (0.0..=1.0).contains(&visibility),
                "visibility {visibility} at {x}"
            );
            if x.abs_diff(SIDE as usize / 2) > 32 {
                assert_eq!(visibility, hard, "outside penumbra at {x}");
            }
            if (0.1..0.9).contains(&visibility) {
                *width += 1;
            }
        }
    }
    let [contact, distant] = widths;
    assert!((1..=4).contains(&contact), "contact width: {contact}");
    assert!(
        distant >= 12 && distant > 4 * contact,
        "10–90% widths: {widths:?}"
    );
}
