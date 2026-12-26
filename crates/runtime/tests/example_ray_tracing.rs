//! Headless visual probes for solari and solari_reflections. Arcana doesn't enable
//! bevy_solari: these exercise the underlying wgpu ray queries, not its render graph,
//! temporal sampling or denoiser. A Vulkan software ICD can also run these tests.
#![cfg(feature = "sky")]

use bevy::{prelude::default, tasks::block_on};
use std::{sync::mpsc, time::Duration};
use wgpu::{self as gpu, util::DeviceExt};

fn ray_device() -> (gpu::Device, gpu::Queue) {
    let instance = gpu::Instance::new(gpu::InstanceDescriptor {
        backends: gpu::Backends::VULKAN,
        ..gpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on(instance.request_adapter(&default())).expect("need Vulkan");
    let info = adapter.get_info();
    eprintln!("Ray queries: {} ({:?})", info.name, info.device_type);
    let required_features = gpu::Features::EXPERIMENTAL_RAY_QUERY;
    assert!(
        adapter.features().contains(required_features),
        "{} lacks ray queries",
        info.name
    );
    // SAFETY: opt into wgpu's experimental ray queries only for these ignored
    // tests, accepting the risk of (and reporting) implementation bugs.
    #[allow(unsafe_code)]
    let experimental_features = unsafe { gpu::ExperimentalFeatures::enabled() };
    block_on(adapter.request_device(&gpu::DeviceDescriptor {
        required_features,
        required_limits: gpu::Limits::default()
            .using_minimum_supported_acceleration_structure_values(),
        experimental_features,
        ..default()
    }))
    .unwrap()
}

// Row-major transforms of a single unit quad. Instance 0 is always the receiver.
type Quad = [f32; 12];

fn quad(x: f32, z: f32, half_width: f32, tilt: f32) -> Quad {
    [half_width, 0., 0., x, 0., 2., 0., 0., tilt, 0., 1., z]
}

const SHADER: &str = r#"
enable wgpu_ray_query;
@group(0) @binding(0) var scene: acceleration_structure;
@group(0) @binding(1) var image: texture_storage_2d<rgba8unorm, write>;
override roughness: f32 = 0.;

fn trace(p: vec3f, d: vec3f) -> RayIntersection {
    var query: ray_query;
    rayQueryInitialize(&query, scene, RayDesc(0u, 255u, 0.001, 20., p, d));
    while rayQueryProceed(&query) {}
    return rayQueryGetCommittedIntersection(&query);
}

const up = vec3f(0., 0., 1.);

// Orthographic camera between the receiver and the other objects.
fn primary(pixel: vec2u) -> vec3f {
    let xy = (vec2f(pixel) + 0.5) / 32. - vec2f(1., 0.5);
    let eye = vec3f(xy, 0.05);
    let hit = trace(eye, -up);
    return eye - up * hit.t;
}

// Rotate each row's stratified sample pattern to avoid left/right bias.
fn sample_disk(i: u32, row: u32) -> vec3f {
    let angle = f32(i) * 2.399963 + f32(row) * (6.283185 / 32.);
    let r2 = (f32(i) + 0.5) / 64.;
    return vec3f(sqrt(r2) * vec2f(cos(angle), sin(angle)), sqrt(1. - r2));
}

@compute @workgroup_size(8, 8)
fn indirect(@builtin(global_invocation_id) id: vec3u) {
    let p = primary(id.xy);
    let direct = select(0., 1., trace(p, up).kind == 0u);
    var bounce = 0.;
    for (var i = 0u; i < 64u; i++) {
        let d = sample_disk(i, id.y);
        let hit = trace(p, d);
        // Only the inclined white panel reflects light. The shade is black.
        if hit.kind != 0u && hit.instance_index == 2u {
            let q = p + d * hit.t;
            let n = normalize(vec3f(-2. * sign(q.x), 0., 1.));
            if dot(n, -d) > 0. && trace(q + n * 0.002, up).kind == 0u {
                bounce += dot(n, up) / 64.;
            }
        }
    }
    // Separate light passes so a change in shadow alone can't pass as a bounce.
    textureStore(image, id.xy, vec4f(bounce, direct, 0., 1.));
}

@compute @workgroup_size(8, 8)
fn reflections(@builtin(global_invocation_id) id: vec3u) {
    let p = primary(id.xy);
    var energy = 0.;
    for (var i = 0u; i < 64u; i++) {
        let h = sample_disk(i, id.y);
        let micro_normal = normalize(vec3f(h.xy * roughness * roughness, h.z));
        let d = reflect(-up, micro_normal);
        if d.z > 0. && trace(p, d).kind != 0u {
            energy += 1. / 64.;
        }
    }
    textureStore(image, id.xy, vec4f(vec3f(energy), 1.));
}
"#;

fn render(
    device: &gpu::Device,
    queue: &gpu::Queue,
    quads: &[Quad],
    pass: &str,
    roughness: f64,
) -> Vec<[u8; 4]> {
    let positions: [[f32; 3]; 6] = [
        [-1., -1., 0.],
        [1., -1., 0.],
        [1., 1., 0.],
        [-1., -1., 0.],
        [1., 1., 0.],
        [-1., 1., 0.],
    ];
    let vertices = device.create_buffer_init(&gpu::util::BufferInitDescriptor {
        label: None,
        contents: &positions
            .into_iter()
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>(),
        usage: gpu::BufferUsages::BLAS_INPUT,
    });
    let size = gpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: gpu::VertexFormat::Float32x3,
        vertex_count: 6,
        index_format: None,
        index_count: None,
        flags: gpu::AccelerationStructureGeometryFlags::OPAQUE,
    };
    let flags = gpu::AccelerationStructureFlags::PREFER_FAST_TRACE;
    let update_mode = gpu::AccelerationStructureUpdateMode::Build;
    let blas = device.create_blas(
        &gpu::CreateBlasDescriptor {
            label: None,
            flags,
            update_mode,
        },
        gpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size.clone()],
        },
    );
    let mut tlas = device.create_tlas(&gpu::CreateTlasDescriptor {
        label: None,
        flags,
        update_mode,
        max_instances: quads.len() as u32,
    });
    for (i, &transform) in quads.iter().enumerate() {
        tlas[i] = Some(gpu::TlasInstance::new(&blas, transform, 0, 255));
    }
    let mut commands = device.create_command_encoder(&default());
    commands.build_acceleration_structures(
        [&gpu::BlasBuildEntry {
            blas: &blas,
            geometry: gpu::BlasGeometries::TriangleGeometries(vec![gpu::BlasTriangleGeometry {
                size: &size,
                vertex_buffer: &vertices,
                first_vertex: 0,
                vertex_stride: 12,
                index_buffer: None,
                first_index: None,
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        }],
        [&tlas],
    );
    let pipeline = device.create_compute_pipeline(&gpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: None,
            source: gpu::ShaderSource::Wgsl(SHADER.into()),
        }),
        entry_point: Some(pass),
        compilation_options: gpu::PipelineCompilationOptions {
            constants: &[("roughness", roughness)],
            ..default()
        },
        cache: None,
    });
    // 64 RGBA pixels give one aligned 256-byte row.
    let image = device.create_texture(&gpu::TextureDescriptor {
        label: None,
        size: gpu::Extent3d {
            width: 64,
            height: 32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        format: gpu::TextureFormat::Rgba8Unorm,
        usage: gpu::TextureUsages::STORAGE_BINDING | gpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let group = device.create_bind_group(&gpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            gpu::BindGroupEntry {
                binding: 0,
                resource: tlas.as_binding(),
            },
            gpu::BindGroupEntry {
                binding: 1,
                resource: gpu::BindingResource::TextureView(&image.create_view(&default())),
            },
        ],
    });
    {
        let mut compute = commands.begin_compute_pass(&default());
        compute.set_pipeline(&pipeline);
        compute.set_bind_group(0, &group, &[]);
        compute.dispatch_workgroups(8, 4, 1);
    }
    let dst = device.create_buffer(&gpu::BufferDescriptor {
        label: None,
        size: 256 * 32,
        usage: gpu::BufferUsages::COPY_DST | gpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    commands.copy_texture_to_buffer(
        image.as_image_copy(),
        gpu::TexelCopyBufferInfo {
            buffer: &dst,
            layout: gpu::TexelCopyBufferLayout {
                bytes_per_row: Some(256),
                ..default()
            },
        },
        image.size(),
    );
    let submission = queue.submit([commands.finish()]);
    let (tx, rx) = mpsc::channel();
    let slice = dst.slice(..);
    slice.map_async(gpu::MapMode::Read, move |result| tx.send(result).unwrap());
    device
        .poll(gpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(30)),
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    let pixels = slice
        .get_mapped_range()
        .unwrap()
        .chunks_exact(4)
        .map(|bytes| bytes.try_into().unwrap())
        .collect();
    dst.unmap();
    pixels
}

#[test]
#[ignore = "requires Vulkan ray queries"]
fn solari() {
    let (device, queue) = ray_device();
    let frame = |side: f32| {
        let scene = [
            quad(0., 0., 2., 0.),
            quad(0., 1.5, 0.8, 0.),
            quad(side * 1.15, 0.46, 0.175, side * 0.35),
        ];
        render(&device, &queue, &scene, "indirect", 0.)
    };
    let left = frame(-1.);
    let right = frame(1.);
    // Both patches are always fully shadowed. Only reflected light should move.
    let patch = |image: &[[u8; 4]], x: usize| {
        let mut energy = 0;
        for row in image.chunks_exact(64) {
            assert_eq!(row[2][1], 255, "unobstructed receiver must see the sun");
            for pixel in &row[x..x + 8] {
                assert_eq!(pixel[1], 0, "direct light leaked into the shadow");
                energy += u32::from(pixel[0]);
            }
        }
        energy / (32 * 8)
    };
    for (image, near, far) in [(&left, 8, 48), (&right, 48, 8)] {
        let (lit, dim) = (patch(image, near), patch(image, far));
        eprintln!("shadow bounce: near={lit}, far={dim}");
        assert!(
            lit > 2 * dim + 5,
            "bounce did not follow the panel: {lit} vs {dim}"
        );
    }
}

#[test]
#[ignore = "requires Vulkan ray queries"]
fn solari_reflections() {
    let (device, queue) = ray_device();
    let mut scene = vec![quad(0., 0., 2., 0.)];
    // Overhead luminous slats reflect as alternating four-pixel stripes.
    for i in -8..8 {
        scene.push(quad(i as f32 * 0.25 + 0.0625, 1., 0.0625, 0.));
    }
    let mirror = render(&device, &queue, &scene, "reflections", 0.);
    let rough = render(&device, &queue, &scene, "reflections", 0.4);
    let mut contrast = 0;
    let mut energy = 0;
    for (a, b) in mirror.chunks_exact(8).zip(rough.chunks_exact(8)) {
        for i in 0..4 {
            assert_eq!((a[i][0], a[i + 4][0]), (255, 0), "mirror lost the slats");
            contrast += u32::from(b[i][0].abs_diff(b[i + 4][0]));
            energy += u32::from(b[i][0]) + u32::from(b[i + 4][0]);
        }
    }
    let pairs = mirror.len() as u32 / 2;
    let contrast = contrast / pairs;
    let mean = energy / (2 * pairs);
    eprintln!("rough contrast={contrast}, mean={mean}");
    assert!(contrast < 64, "rough surface still has distinct stripes");
    assert!((90..155).contains(&mean), "reflection disappeared");
}
