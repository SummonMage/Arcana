//! Offscreen task/mesh shader examples. `sky` enables wgpu but not Bevy's
//! MeshletPlugin: use procedural clusters, not the bunny loader or PBR passes.
#![cfg(feature = "sky")]

use bevy::{
    prelude::{Color as BevyColor, ColorToPacked, StandardMaterial, default},
    tasks::block_on,
};
use std::{sync::mpsc, time::Duration};
use wgpu::{
    util::{BufferInitDescriptor, DeviceExt},
    *,
};

const SIDE: u32 = 128;
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
type Pixel = [u8; 4];

// One task per unit patch. Simplify when the maximum displacement projected
// onto a 128px viewport at a 90 degree vertical FOV is smaller than a pixel.
// Neighboring patches have different error bounds but identical flat borders.
const SHADER: &str = r#"
enable wgpu_mesh_shader;

struct View { eye: vec3f, triangle: u32 }
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> materials: array<u32>;

struct Patch { tile: vec2u, cells: u32, error: f32 }
var<task_payload> cluster: Patch;

@task @payload(cluster) @workgroup_size(1)
fn choose(@builtin(workgroup_id) id: vec3u) -> @builtin(mesh_task_size) vec3u {
    let error = select(0.16, 0.08, (id.x + id.y) % 2u == 1u);
    let cells = select(1u, 8u, error * 64.0 / view.eye.z >= 1.0);
    cluster = Patch(id.xy, cells, error);
    return vec3u(1);
}

struct Vertex { @builtin(position) pos: vec4f, @location(0) rgb: vec3f }
struct Triangle { @builtin(triangle_indices) indices: vec3u }
struct Output {
    @builtin(vertices) vertices: array<Vertex, 81>,
    @builtin(primitives) faces: array<Triangle, 128>,
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
}
var<workgroup> geo: Output;

@mesh(geo) @payload(cluster) @workgroup_size(1)
fn generate() {
    if view.triangle != 0u {
        geo.vertex_count = 3u;
        geo.primitive_count = 1u;
        geo.vertices[0] = Vertex(vec4f(-0.75,  0.75, 0.5, 1), vec3f(1,0,0));
        geo.vertices[1] = Vertex(vec4f( 0.75,  0.75, 0.5, 1), vec3f(0,1,0));
        geo.vertices[2] = Vertex(vec4f(-0.75, -0.75, 0.5, 1), vec3f(0,0,1));
        geo.faces[0] = Triangle(vec3u(0,1,2));
    } else {
        let n = cluster.cells;
        let stride = n + 1u;
        let rgb = unpack4x8unorm(materials[cluster.tile.y * 16u + cluster.tile.x]).rgb;
        geo.vertex_count = stride * stride;
        geo.primitive_count = 2u * n * n;
        for (var y = 0u; y <= n; y++) {
            for (var x = 0u; x <= n; x++) {
                let i = y * stride + x;
                let uv = vec2f(f32(x), f32(y)) / f32(n);
                let xy = (vec2f(cluster.tile) + uv - 8.0) * vec2f(1,-1) - view.eye.xy;
                // Keep the perimeter coplanar. Ridges span two vertices
                // so even subpixel shifts leave samples near their peaks.
                let peak = y > 0u && y < n && x > 0u && x < n && x % 3u != 0u;
                let distance = view.eye.z - select(0.0, cluster.error, peak);
                geo.vertices[i] = Vertex(vec4f(xy, 4.0, distance), rgb);
                if x < n && y < n {
                    let face = 2u * (y * n + x);
                    geo.faces[face] = Triangle(vec3u(i, i+1u, i+stride));
                    geo.faces[face+1u] = Triangle(vec3u(i+1u, i+stride+1u, i+stride));
                }
            }
        }
    }
}

// Amplify depth relative to the flat surface so even a far ridge would
// survive quantization into the 8-bit alpha channel.
@fragment fn shade(v: Vertex) -> @location(0) vec4f {
    return vec4f(v.rgb, v.pos.z + 32.0 * (v.pos.z - 4.0 / view.eye.z));
}
"#;

struct Renderer {
    device: Device,
    queue: Queue,
    pipeline: RenderPipeline,
}

impl Renderer {
    fn new() -> Self {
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
        let required_features = Features::EXPERIMENTAL_MESH_SHADER;
        assert!(
            adapter.features().contains(required_features),
            "{:?} lacks task/mesh shaders",
            adapter.get_info()
        );
        // SAFETY: accept wgpu's experimental API risks only for these ignored
        // software Vulkan tests, with fixed shaders and bounded dispatches.
        #[allow(unsafe_code)]
        let experimental_features = unsafe { ExperimentalFeatures::enabled() };
        let (device, queue) = block_on(adapter.request_device(&DeviceDescriptor {
            required_features,
            required_limits: Limits::default().using_recommended_minimum_mesh_shader_values(),
            experimental_features,
            ..default()
        }))
        .unwrap();
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("procedural meshlets"),
            source: ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_mesh_pipeline(&MeshPipelineDescriptor {
            label: None,
            layout: None,
            task: Some(TaskState {
                module: &module,
                entry_point: Some("choose"),
                compilation_options: default(),
            }),
            mesh: MeshState {
                module: &module,
                entry_point: Some("generate"),
                compilation_options: default(),
            },
            fragment: Some(FragmentState {
                module: &module,
                entry_point: Some("shade"),
                compilation_options: default(),
                targets: &[Some(FORMAT.into())],
            }),
            primitive: default(),
            depth_stencil: None,
            multisample: default(),
            multiview: None,
            cache: None,
        });
        Self {
            device,
            queue,
            pipeline,
        }
    }

    fn render(&self, eye: [f32; 3], grid: Option<&[Pixel; 256]>) -> Vec<Pixel> {
        let d = &self.device;
        let view = eye
            .into_iter()
            .map(f32::to_bits)
            .chain([u32::from(grid.is_none())])
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let camera = d.create_buffer_init(&BufferInitDescriptor {
            label: None,
            contents: &view,
            usage: BufferUsages::UNIFORM,
        });
        let palette = d.create_buffer_init(&BufferInitDescriptor {
            label: None,
            contents: grid.map_or(&[0; 4], |pixels| pixels.as_flattened()),
            usage: BufferUsages::STORAGE,
        });
        let group = d.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: camera.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: palette.as_entire_binding(),
                },
            ],
        });
        let image = d.create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width: SIDE,
                height: SIDE,
                depth_or_array_layers: 1,
            },
            dimension: TextureDimension::D2,
            format: FORMAT,
            mip_level_count: 1,
            sample_count: 1,
            view_formats: &[],
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        });
        let mut encoder = d.create_command_encoder(&default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &image.create_view(&default()),
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                ..default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            let tasks = if grid.is_some() { 16 } else { 1 };
            pass.draw_mesh_tasks(tasks, tasks, 1);
        }
        let staging = d.create_buffer(&BufferDescriptor {
            label: None,
            size: (SIDE * SIDE * 4).into(),
            mapped_at_creation: false,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        });
        encoder.copy_texture_to_buffer(
            image.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &staging,
                layout: TexelCopyBufferLayout {
                    bytes_per_row: Some(SIDE * 4),
                    ..default()
                },
            },
            image.size(),
        );
        let index = self.queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        let slice = staging.slice(..);
        slice.map_async(MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        d.poll(PollType::Wait {
            submission_index: Some(index),
            timeout: Some(Duration::from_secs(30)),
        })
        .unwrap();
        rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
        let pixels = slice
            .get_mapped_range()
            .unwrap()
            .chunks_exact(4)
            .map(|rgba| rgba.try_into().unwrap())
            .collect();
        staging.unmap();
        pixels
    }
}

#[test]
#[ignore = "requires Vulkan software adapter with experimental task and mesh shaders"]
fn mesh_shader_intro() {
    let pixels = Renderer::new().render([0., 0., 8.], None);
    // Projected RGB vertices at (16,16), (112,16), (16,112).
    for (x, y) in [(17, 17), (108, 17), (17, 108), (47, 47), (64, 32)] {
        let g = (x as f32 - 15.5) / 96.;
        let b = (y as f32 - 15.5) / 96.;
        let pixel = pixels[y * SIDE as usize + x];
        for (value, expected) in pixel.into_iter().zip([1. - g - b, g, b, 0.5]) {
            assert!(
                value.abs_diff((expected * 255.).round() as u8) <= 1,
                "{x},{y}: {pixel:?}"
            );
        }
    }
    assert_eq!(pixels[96 * SIDE as usize + 96], [0; 4]);
}

#[test]
#[ignore = "requires Vulkan software adapter with experimental task and mesh shaders"]
fn meshlet() {
    let renderer = Renderer::new();
    for (distance, width, flat) in [(8., 128, 128), (16., 64, 64)] {
        let pixels = renderer.render([0., 0., distance], Some(&[[255; 4]; 256]));
        let start = (128 - width) / 2;
        let mut relief = [false; 256];
        for (i, pixel) in pixels.iter().enumerate() {
            let (x, y) = (i % 128, i / 128);
            let bounds = start..start + width;
            if bounds.contains(&x) && bounds.contains(&y) {
                assert_eq!(
                    &pixel[..3],
                    &[255; 3],
                    "hole at {x},{y} distance {distance}"
                );
                let tile = (y - start) / (width / 16) * 16 + (x - start) / (width / 16);
                relief[tile] |= pixel[3] > flat + 1;
            } else {
                assert_eq!(*pixel, [0; 4]);
            }
        }
        for (i, raised) in relief.into_iter().enumerate() {
            assert_eq!(raised, width == 128 && (i / 16 + i % 16) % 2 == 0, "tile {i}");
        }
    }
}

#[test]
#[ignore = "requires Vulkan software adapter with experimental task and mesh shaders"]
fn many_meshlet_materials() {
    let renderer = Renderer::new();
    let materials = std::array::from_fn(|i| {
        let material = StandardMaterial {
            base_color: BevyColor::srgb((i % 16) as f32 / 16., 0.5, (i / 16) as f32 / 16.),
            ..default()
        };
        material.base_color.to_srgba().to_u8_array()
    });
    // A fractional-tile camera pan moves every boundary by an exact pixel count.
    for (dx, dy) in [(0, 0), (3, 5)] {
        let eye = [dx as f32 / 8., -(dy as f32) / 8., 8.];
        let pixels = renderer.render(eye, Some(&materials));
        for (i, pixel) in pixels.iter().enumerate() {
            let (x, y) = (i % 128 + dx, i / 128 + dy);
            if x < 128 && y < 128 {
                let expected = materials[y / 8 * 16 + x / 8];
                assert_eq!(
                    &pixel[..3],
                    &expected[..3],
                    "world {x},{y} pan {dx},{dy}"
                );
            } else {
                assert_eq!(*pixel, [0; 4]);
            }
        }
    }
}
