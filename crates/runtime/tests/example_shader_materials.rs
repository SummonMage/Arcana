//! Small offscreen versions of Bevy's shader examples. Use lavapipe by default
//! or set ARCANA_TEST_HARDWARE=1 for Vulkan hardware. Run serially.
#![cfg(feature = "sky")]

use bevy::{
    app::PluginsState,
    mesh::MeshTag,
    prelude::*,
    render::{
        RenderApp, RenderPlugin,
        gpu_component_array_buffer::{
            GpuComponentArray, GpuComponentArrayBuffer, GpuComponentArrayBufferPlugin,
        },
        pipelined_rendering::PipelinedRenderingPlugin,
        renderer::{RenderAdapterInfo, RenderDevice, RenderQueue},
        settings::{Backends, WgpuSettings},
        storage::{GpuShaderBuffer, ShaderBuffer},
    },
    window::ExitCondition,
    winit::WinitPlugin,
};
use std::{sync::mpsc, time::Duration};
use wgpu::{BufferUsages as B, TextureFormat as Format, TextureUsages as T};

// 64 RGBA8 pixels make one aligned copy row. No surface or swapchain.
const WIDTH: u32 = 64;
const HEIGHT: u32 = 32;
type Pixel = [u8; 4];
const RED: Pixel = [255, 0, 0, 255];
const GREEN: Pixel = [0, 255, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];

struct Gpu {
    app: App,
    device: RenderDevice,
    queue: RenderQueue,
}

const TRIANGLE: &str = r#"
    @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
        let corners = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
        return vec4f(corners[i], 0, 1);
    }
"#;

impl Gpu {
    fn new() -> Self {
        let software = std::env::var_os("ARCANA_TEST_HARDWARE").is_none();
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                })
                .set(RenderPlugin {
                    render_creation: WgpuSettings {
                        backends: Some(Backends::VULKAN),
                        force_fallback_adapter: software,
                        ..default()
                    }
                    .into(),
                    synchronous_pipeline_compilation: true,
                    ..default()
                })
                .disable::<WinitPlugin>()
                .disable::<bevy::audio::AudioPlugin>()
                .disable::<bevy::gilrs::GilrsPlugin>()
                .disable::<bevy::log::LogPlugin>()
                .disable::<PipelinedRenderingPlugin>(),
        );
        app.add_plugins(GpuComponentArrayBufferPlugin::<Tint>::default());
        while app.plugins_state() == PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
        }
        app.finish();
        app.cleanup();
        app.update();
        let world = app.sub_app(RenderApp).world();
        let info = world.resource::<RenderAdapterInfo>();
        assert_eq!(info.device_type == wgpu::DeviceType::Cpu, software);
        assert_eq!(info.backend, wgpu::Backend::Vulkan);
        let device = world.resource::<RenderDevice>().clone();
        let queue = world.resource::<RenderQueue>().clone();
        Self { app, device, queue }
    }

    fn raw(&self) -> &wgpu::Device {
        self.device.wgpu_device()
    }

    fn texture(&self, format: Format) -> wgpu::Texture {
        self.raw().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: T::RENDER_ATTACHMENT | T::TEXTURE_BINDING | T::COPY_SRC | T::COPY_DST,
            view_formats: &[],
        })
    }

    fn painted(&self, paint: impl Fn(u32, u32) -> Pixel) -> wgpu::Texture {
        let texture = self.texture(Format::Rgba8Unorm);
        let mut pixels = Vec::new();
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                pixels.extend(paint(x, y));
            }
        }
        self.queue.write_texture(
            texture.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout { bytes_per_row: Some(WIDTH * 4), ..default() },
            texture.size(),
        );
        texture
    }

    fn buffer(&self, bytes: &[u8], usage: B) -> wgpu::Buffer {
        use wgpu::util::DeviceExt;
        self.raw().create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None, contents: bytes, usage,
        })
    }

    fn pipeline(
        &self,
        wgsl: &str,
        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
        layout: Option<&wgpu::BindGroupLayout>,
        depth: bool,
    ) -> wgpu::RenderPipeline {
        let module = self.raw().create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let layout = layout.map(|group| {
            self.raw().create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None, bind_group_layouts: &[Some(group)], immediate_size: 0,
            })
        });
        self.raw().create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: layout.as_ref(),
            vertex: wgpu::VertexState {
                module: &module, entry_point: Some("vs"), buffers, compilation_options: default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module, entry_point: Some("fs"), compilation_options: default(),
                targets: &[Some(Format::Rgba8Unorm.into())],
            }),
            primitive: default(),
            depth_stencil: depth.then_some(wgpu::DepthStencilState {
                format: Format::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: default(),
                bias: default(),
            }),
            multisample: default(),
            multiview_mask: None,
            cache: None,
        })
    }

    fn group(
        &self,
        pipeline: &wgpu::RenderPipeline,
        resources: &[wgpu::BindingResource<'_>],
    ) -> wgpu::BindGroup {
        let entries: Vec<_> = resources.iter().enumerate().map(|(i, value)| {
            wgpu::BindGroupEntry { binding: i as u32, resource: value.clone() }
        }).collect();
        self.raw().create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &pipeline.get_bind_group_layout(0), entries: &entries,
        })
    }

    fn render(
        &self,
        depth: Option<&wgpu::TextureView>,
        draw: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) -> wgpu::Texture {
        let target = self.texture(Format::Rgba8Unorm);
        let mut commands = self.raw().create_command_encoder(&default());
        {
            let mut pass = commands.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.create_view(&default()),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..default()
            });
            draw(&mut pass);
        }
        self.queue.submit([commands.finish()]);
        target
    }

    fn fullscreen(&self, fragment: &str, bindings: &[wgpu::BindingResource<'_>]) -> wgpu::Texture {
        let pipeline = self.pipeline(&format!("{TRIANGLE}{fragment}"), &[], None, false);
        let group = self.group(&pipeline, bindings);
        self.render(None, |pass| {
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        })
    }

    fn pixels(&self, texture: &wgpu::Texture) -> Vec<Pixel> {
        let buffer = self.raw().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(WIDTH * HEIGHT * 4),
            usage: B::MAP_READ | B::COPY_DST,
            mapped_at_creation: false,
        });
        let mut commands = self.raw().create_command_encoder(&default());
        commands.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { bytes_per_row: Some(WIDTH * 4), ..default() },
            },
            texture.size(),
        );
        let submission = self.queue.submit([commands.finish()]);
        let (tx, rx) = mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| tx.send(result).unwrap());
        self.raw().poll(wgpu::PollType::Wait {
            submission_index: Some(submission), timeout: Some(Duration::from_secs(30)),
        }).unwrap();
        rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
        let pixels = buffer.slice(..).get_mapped_range().unwrap().chunks_exact(4)
            .map(|p| p.try_into().unwrap()).collect();
        buffer.unmap();
        pixels
    }
}

#[test]
#[ignore = "requires Vulkan"]
fn shader_material_screenspace_texture() {
    let gpu = Gpu::new();
    let source = gpu.painted(|x, y| [4 * x as u8, 8 * y as u8, 128, 255]);
    let scene = gpu.fullscreen(r#"
        @group(0) @binding(0) var image: texture_2d<f32>;
        @group(0) @binding(1) var s: sampler;
        @fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
            let screen_uv = p.xy / vec2f(64,32);
            return textureSample(image, s, screen_uv);
        }
    "#, &[
        wgpu::BindingResource::TextureView(&source.create_view(&default())),
        wgpu::BindingResource::Sampler(&gpu.raw().create_sampler(&default())),
    ]);
    let filtered = gpu.fullscreen(r#"
        @group(0) @binding(0) var scene: texture_2d<f32>;
        @fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
            let rgb = textureLoad(scene, vec2i(p.xy), 0).rgb;
            let gray = dot(rgb, vec3f(0.299, 0.587, 0.114));
            return vec4f(vec3f(gray), 1);
        }
    "#, &[wgpu::BindingResource::TextureView(&scene.create_view(&default()))]);
    let scene = gpu.pixels(&scene);
    for (i, pixel) in gpu.pixels(&filtered).iter().enumerate() {
        let r = (i % 64 * 4) as u8;
        let g = (i / 64 * 8) as u8;
        assert_eq!(scene[i], [r, g, 128, 255]);
        let gray = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * 128.).round() as u8;
        assert!(pixel[0].abs_diff(gray) <= 1);
        assert_eq!(*pixel, [pixel[0], pixel[0], pixel[0], 255]);
    }
}

#[derive(Component)]
struct Tint([f32; 4]);

impl GpuComponentArrayBuffer for Tint {
    type QueryData = &'static Tint;
    type QueryFilter = ();
    type Out = [f32; 4];

    fn extract_component(item: &Tint) -> Option<Self::Out> {
        Some(item.0)
    }
}

#[test]
#[ignore = "requires Vulkan"]
fn gpu_component_array_buffer() {
    use bevy::render::render_asset::RenderAssets;
    let mut gpu = Gpu::new();
    let world = gpu.app.world_mut();
    let colors = GpuComponentArray::<Tint>::new(&mut world.resource_mut::<Assets<ShaderBuffer>>());
    let handle = colors.buffer.clone();
    world.insert_resource(colors);
    let a = world.spawn(Tint([1., 0., 0., 1.])).id();
    let b = world.spawn(Tint([0., 1., 0., 1.])).id();
    let c = world.spawn(Tint([0., 0., 1., 1.])).id();
    let draw = |gpu: &mut Gpu, entities: &[Entity]| {
        gpu.app.update();
        let tags: Vec<_> = entities.iter().flat_map(|e| {
            gpu.app.world().get::<MeshTag>(*e).unwrap().value.to_le_bytes()
        }).collect();
        let instances = gpu.buffer(&tags, B::VERTEX);
        let buffers = gpu.app.sub_app(RenderApp).world().resource::<RenderAssets<GpuShaderBuffer>>();
        let storage = &buffers.get(&handle).unwrap().buffer;
        let pipeline = gpu.pipeline(r#"
            @group(0) @binding(0) var<storage, read> colors: array<vec4f>;
            struct Vertex { @builtin(position) p: vec4f, @location(0) color: vec4f }
            @vertex fn vs(@builtin(vertex_index) i: u32, @builtin(instance_index) n: u32,
                          @location(0) tag: u32) -> Vertex {
                let pos = array(vec2f(-.2,-.8),vec2f(.2,-.8),vec2f(0,.8))[i];
                return Vertex(vec4f(pos + vec2f(.5*f32(n)-.5,0),0,1), colors[tag]);
            }
            @fragment fn fs(v: Vertex) -> @location(0) vec4f { return v.color; }
        "#, &[Some(wgpu::VertexBufferLayout {
            array_stride: 4, step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Uint32],
        })], None, false);
        let group = gpu.group(&pipeline, &[storage.as_entire_binding()]);
        let image = gpu.render(None, |pass| {
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_vertex_buffer(0, instances.slice(..));
            pass.draw(0..3, 0..entities.len() as u32);
        });
        let pixels = gpu.pixels(&image);
        [16, 32, 48].map(|x| pixels[16 * 64 + x])
    };
    assert_eq!(draw(&mut gpu, &[c, a, b]), [BLUE, RED, GREEN]);
    gpu.app.world_mut().despawn(a);
    gpu.app.world_mut().get_mut::<Tint>(b).unwrap().0 = [1., 1., 0., 1.];
    assert_eq!(draw(&mut gpu, &[b, c]), [[255, 255, 0, 255], BLUE, [0; 4]]);
}

#[test]
#[ignore = "requires Vulkan"]
fn deferred_raymarch() {
    let gpu = Gpu::new();
    let depth = gpu.texture(Format::Depth32Float).create_view(&default());
    // Reverse Z: keep the nearer of the two surfaces. Misses must preserve
    // the first draw's normal and depth, not replace them with a clear value.
    let plane = gpu.pipeline(&format!("{TRIANGLE}{}", r#"
        struct Out { @location(0) normal: vec4f, @builtin(frag_depth) depth: f32 }
        @fragment fn fs(@builtin(position) p: vec4f) -> Out {
            return Out(vec4f(0,1,0,1), select(.25, .95, p.x < 32));
        }
    "#), &[], None, true);
    let sphere = gpu.pipeline(&format!("{TRIANGLE}{}", r#"
        struct Out { @location(0) normal: vec4f, @builtin(frag_depth) depth: f32 }
        @fragment fn fs(@builtin(position) p: vec4f) -> Out {
            let origin = vec3f((p.xy - vec2f(32,16))/16., 2.);
            var t = 0.;
            for (var step = 0; step < 48; step++) {
                let hit = origin - vec3f(0,0,t);
                let d = length(hit) - .75;
                if d < .0001 {
                    return Out(vec4f(normalize(hit)*.5+.5, 1), 1.-t/4.);
                }
                t += d;
                if t > 4. { break; }
            }
            discard;
        }
    "#), &[], None, true);
    let normals = gpu.render(Some(&depth), |pass| {
        for pipeline in [&plane, &sphere] {
            pass.set_pipeline(pipeline);
            pass.draw(0..3, 0..1);
        }
    });
    let display = gpu.fullscreen(r#"
        @group(0) @binding(0) var depths: texture_depth_2d;
        @group(0) @binding(1) var normals: texture_2d<f32>;
        @fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
            let d = textureLoad(depths, vec2i(p.xy), 0);
            let n = textureLoad(normals, vec2i(p.xy), 0);
            return vec4f(n.xyz, d);
        }
    "#, &[
        wgpu::BindingResource::TextureView(&depth),
        wgpu::BindingResource::TextureView(&normals.create_view(&default())),
    ]);
    let pixels = gpu.pixels(&display);
    let row = &pixels[16 * 64..17 * 64];
    assert_eq!(row[31], [0, 255, 0, 242]);
    assert_eq!(row[55], [0, 255, 0, 64]);
    assert!(row[32][2] >= 254 && row[32][3].abs_diff(175) <= 1);
    assert!(row[42][0] > 230 && row[42][2] < 200 && row[42][3] < row[32][3]);
}
