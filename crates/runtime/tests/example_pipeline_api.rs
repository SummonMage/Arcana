//! Headless render-phase examples. Run serially with a Vulkan software adapter.
#![cfg(feature = "sky")]

use bevy::{
    app::PluginsState,
    camera::RenderTarget,
    core_pipeline::core_3d::{
        Opaque3d, Opaque3dBatchSetKey, Opaque3dBinKey, Transparent3d, TransparentSortingInfo3d,
    },
    mesh::{MeshVertexBufferLayoutRef, MeshVertexBufferLayouts},
    prelude::*,
    render::{
        batching::gpu_preprocessing::GpuPreprocessingMode,
        pipelined_rendering::PipelinedRenderingPlugin,
        render_phase::*,
        render_resource::*,
        renderer::{RenderDevice, RenderQueue},
        view::{NoIndirectDrawing, RetainedViewEntity},
        RenderApp, RenderPlugin,
    },
    window::ExitCondition,
    winit::WinitPlugin,
};
use std::{sync::mpsc, time::Duration};

fn headless() -> App {
    headless_with(|_| {})
}

fn headless_with(configure: impl FnOnce(&mut App)) -> App {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(arcana_runtime::bevy_lab::gltf_plugin())
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    );
    configure(&mut app);
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    app
}

#[test]
#[ignore = "requires Vulkan"]
fn lab_update_and_undo() {
    use arcana_runtime::bevy_lab;
    use bevy::camera::visibility::RenderLayers;

    let mut app = headless_with(|app| {
        app.add_plugins((
            arcana_runtime::bevy_controls::plugin,
            arcana_runtime::bevy_playback::plugin,
            bevy_lab::plugin,
        ));
    });
    app.insert_resource(bevy::render::error_handler::RenderErrorHandler(|error, _, _| {
        panic!("lab render error: {error:?}")
    }));
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(
        Image::new_target_texture(320, 240, TextureFormat::Rgba8UnormSrgb, None),
    );
    let camera = app.world_mut().spawn((
        Camera3d::default(),
        RenderTarget::Image(target.clone().into()),
        RenderLayers::layer(0),
    )).id();
    app.update();
    let corpus = std::env::var_os("ARCANA_TEST_BUNDLES").map(std::path::PathBuf::from);
    let mut differences = Vec::new();
    if corpus.is_some() {
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    }
    let queue: Vec<_> = bundles::queue().collect();
    for &id in arcana_project::bevy_lab::IDS {
        eprintln!("updating lab {id}");
        let mut render = |scene: &arcana_project::Scene| {
            let root = bevy_lab::spawn(&mut app.world_mut().commands(), camera, scene).unwrap();
            app.world_mut().flush();
            let warmup = if corpus.is_some() { 5 } else { 2 };
            for _ in 0..warmup {
                app.update();
            }
            // A successful schedule tick alone doesn't prove the target rendered.
            let frame = read_frame(&mut app, &target, id);
            app.world_mut().despawn(root);
            app.update();
            let world = app.world_mut();
            assert!(world.get_entity(camera).is_ok(), "{id}");
            assert_eq!(world.query::<&bevy_lab::LabRoot>().iter(world).count(), 0, "{id}");
            assert_eq!(world.query::<&Camera>().iter(world).count(), 1, "{id}");
            frame
        };
        if let Some(root) = &corpus {
            let index = queue.iter().position(|entry| entry == id).unwrap();
            let mut source: Option<Image> = None;
            let mut matched = true;
            for name in bundles::TARGETS {
                let loaded = bundles::load(root, index, name);
                assert!(loaded.scene.entities.iter().flat_map(|e| &e.components)
                    .any(|c| c.kind == arcana_project::bevy_lab::KIND && c.data["id"] == id), "{id} {name}");
                if name == "project" && matches!(id, "compute_shader_game_of_life" | "gpu_readback") {
                    // The first dispatch queues the compute pipeline instead of
                    // advancing the simulation. Warm the cache in a separate
                    // instance, then start each measured scene from generation 0.
                    render(&loaded.scene);
                }
                let frame = render(&loaded.scene);
                if let Some(expected) = &source {
                    if expected.data != frame.data {
                        matched = false;
                        bundles::report_difference(id, name, expected, &frame);
                    }
                } else {
                    source = Some(frame);
                }
            }
            if !matched {
                differences.push(id);
            }
            eprintln!("{} lab {id}", if matched { "matched" } else { "different" });
        } else {
            let scene = serde_json::from_value(serde_json::json!({"name":"check","entities":[
                {"id":"lab","components":[{"kind":"BevyLab","data":{"id":id,"caption":"Check"}}]}
            ]})).unwrap();
            render(&scene);
        }
    }
    assert!(differences.is_empty(), "source/export frame differences: {differences:?}");
}

fn read_frame(app: &mut App, target: &Handle<Image>, id: &str) -> Image {
    use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
    let (tx, rx) = mpsc::sync_channel(1);
    app.world_mut().spawn(Screenshot::image(target.clone()))
        .observe(move |capture: On<ScreenshotCaptured>| {
            tx.send(capture.image.clone()).unwrap();
        });
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let frame = loop {
        app.update();
        let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
        for pipeline in cache.pipelines() {
            if let CachedPipelineState::Err(err) = &pipeline.state {
                panic!("pipeline failed in {id}: {err:?}");
            }
        }
        if let Ok(frame) = rx.try_recv() {
            break frame;
        }
        assert!(std::time::Instant::now() < deadline, "capture timeout: {id}");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(frame.size(), UVec2::new(320, 240), "{id}");
    let pixels = frame.data.as_deref().expect("GPU readback");
    assert!(pixels.chunks_exact(4).any(|p| p != &pixels[..4]), "solid frame: {id}");
    frame
}

#[path = "example_pipeline_api/bundles.rs"]
mod bundles;

const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
const SHADER: &str = r#"
struct Out {
    @builtin(position) position: vec4f,
    @location(0) color: vec4f,
}
@vertex fn triangle(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Out {
    let p = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
    return Out(vec4f(p[v], 0, 1), select(vec4f(1,0,0,1), vec4f(0,1,0,1), i == 1u));
}
@vertex fn mesh(@location(0) position: vec3f, @location(1) color: vec4f) -> Out {
    return Out(vec4f(position, 1), color);
}
@fragment fn fragment(in: Out) -> @location(0) vec4f { return in.color; }
"#;

fn descriptor(entry: &'static str) -> RenderPipelineDescriptor {
    RenderPipelineDescriptor {
        vertex: VertexState {
            entry_point: Some(entry.into()),
            ..default()
        },
        fragment: Some(FragmentState {
            entry_point: Some("fragment".into()),
            targets: vec![Some(FORMAT.into())],
            ..default()
        }),
        ..default()
    }
}

fn render_world(app: &mut App) -> &mut World {
    let world = app.sub_app_mut(RenderApp).world_mut();
    world.resource_mut::<PipelineCache>().set_shader(
        Handle::<Shader>::default().id(),
        Shader::from_wgsl(SHADER, "pipeline_test.wgsl"),
    );
    world
}

struct DrawTriangle;

impl<P: CachedRenderPipelinePhaseItem> Draw<P> for DrawTriangle {
    fn draw<'w>(
        &mut self,
        world: &'w World,
        pass: &mut TrackedRenderPass<'w>,
        _: Entity,
        item: &P,
    ) -> Result<(), DrawError> {
        let cache = world.resource::<PipelineCache>();
        pass.set_render_pipeline(cache.get_render_pipeline(item.cached_pipeline()).unwrap());
        pass.draw(0..3, item.batch_range().clone());
        Ok(())
    }
}

fn register<P: CachedRenderPipelinePhaseItem>(
    world: &mut World,
) -> (CachedRenderPipelineId, DrawFunctionId) {
    let mut cache = world.resource_mut::<PipelineCache>();
    let id = cache.queue_render_pipeline(descriptor("triangle"));
    cache.process_queue();
    let functions = world.resource::<DrawFunctions<P>>();
    (id, functions.write().add(DrawTriangle))
}

// A one-pixel target makes the last covering draw observable, including sort order.
fn pixel<'w>(world: &'w World, draw: impl FnOnce(&mut TrackedRenderPass<'w>)) -> [u8; 4] {
    let device = world.resource::<RenderDevice>();
    let gpu = device.wgpu_device();
    let texture = gpu.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: Extent3d::default(),
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&default());
    let mut encoder = gpu.create_command_encoder(&default());
    let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: default(),
        })],
        ..default()
    });
    draw(&mut TrackedRenderPass::new(device, pass.forget_lifetime()));
    let output = gpu.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 4,
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &output,
            layout: default(),
        },
        texture.size(),
    );
    let index = world.resource::<RenderQueue>().submit([encoder.finish()]);
    let (tx, rx) = mpsc::channel();
    output
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
    gpu.poll(wgpu::PollType::Wait {
        submission_index: Some(index),
        timeout: Some(Duration::from_secs(30)),
    })
    .unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    output
        .slice(..)
        .get_mapped_range()
        .unwrap()
        .as_ref()
        .try_into()
        .unwrap()
}

#[test]
#[ignore = "requires Vulkan (lavapipe)"]
fn custom_phase_item() {
    let mut app = headless();
    let world = render_world(&mut app);
    let (pipeline, draw_function) = register::<Opaque3d>(world);
    let view = world.spawn_empty().id();
    let entity = world.spawn_empty().id();
    let key = RetainedViewEntity::new(view.into(), None, 0);
    let mut phases = ViewBinnedRenderPhases::<Opaque3d>::default();
    phases.prepare_for_new_frame(key, GpuPreprocessingMode::None);
    let phase = phases.get_mut(&key).unwrap();
    phase.add(
        Opaque3dBatchSetKey {
            pipeline,
            draw_function,
            material_bind_group_index: None,
            slabs: default(),
            lightmap_slab: None,
        },
        Opaque3dBinKey {
            asset_id: AssetId::<Mesh>::default().untyped(),
        },
        (entity, entity.into()),
        InputUniformIndex::default(),
        BinnedRenderPhaseType::NonMesh,
    );
    assert_eq!(phase.non_mesh_items.len(), 1);
    assert_eq!(
        pixel(world, |pass| phase.render(pass, world, view).unwrap()),
        [255, 0, 0, 255]
    );
}

#[test]
#[ignore = "requires Vulkan (lavapipe)"]
fn custom_render_phase() {
    let mut app = headless();
    let world = render_world(&mut app);
    let (pipeline, draw_function) = register::<Transparent3d>(world);
    let view = world.spawn_empty().id();
    // Use the 3D distance sort in an independent phase, not the camera's transparent pass.
    let mut phase = SortedRenderPhase::<Transparent3d>::default();
    for i in [1, 0] {
        let entity = world.spawn_empty().id();
        phase.add_transient(Transparent3d {
            entity: (entity, entity.into()),
            pipeline,
            draw_function,
            sorting_info: TransparentSortingInfo3d::AlwaysOnTop,
            distance: i as f32,
            batch_range: i..i + 1,
            extra_index: PhaseItemExtraIndex::None,
            indexed: false,
        });
    }
    let render = |phase: &SortedRenderPhase<Transparent3d>| {
        pixel(world, |pass| phase.render(pass, world, view).unwrap())
    };
    assert_eq!(render(&phase), [255, 0, 0, 255]);
    phase.sort();
    assert_eq!(render(&phase), [0, 255, 0, 255]);
}

struct ColorPipeline;

impl SpecializedMeshPipeline for ColorPipeline {
    type Key = PrimitiveTopology;

    fn specialize(
        &self,
        topology: Self::Key,
        layout: &MeshVertexBufferLayoutRef,
    ) -> Result<RenderPipelineDescriptor, SpecializedMeshPipelineError> {
        let mut desc = descriptor("mesh");
        desc.primitive.topology = topology;
        desc.vertex.buffers.push(layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(1),
        ])?);
        Ok(desc)
    }
}

#[test]
#[ignore = "requires Vulkan (lavapipe)"]
fn specialized_mesh_pipeline() {
    let mut app = headless();
    let world = render_world(&mut app);
    let mut cache = world.resource_mut::<PipelineCache>();
    let mut pipelines = SpecializedMeshPipelines::<ColorPipeline>::default();
    let mut layouts = MeshVertexBufferLayouts::default();
    let mut mesh = Mesh::from(Rectangle::default());
    let missing = mesh.get_mesh_vertex_buffer_layout(&mut layouts);
    let triangles = PrimitiveTopology::TriangleList;
    assert!(pipelines
        .specialize(&cache, &ColorPipeline, triangles, &missing)
        .is_err());
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0; 4]; mesh.count_vertices()]);
    let layout = mesh.get_mesh_vertex_buffer_layout(&mut layouts);
    let mut specialize = |key| {
        pipelines
            .specialize(&cache, &ColorPipeline, key, &layout)
            .unwrap()
    };
    let a = specialize(triangles);
    assert_eq!(a, specialize(triangles));
    let b = specialize(PrimitiveTopology::LineList);
    assert_ne!(a, b);
    cache.process_queue();
    for id in [a, b] {
        assert!(
            cache.get_render_pipeline(id).is_some(),
            "{:?}",
            cache.get_render_pipeline_state(id)
        );
    }
}

#[test]
#[ignore = "requires Vulkan (lavapipe)"]
fn automatic_instancing() {
    let mut app = headless();
    let world = app.world_mut();
    let target = world
        .resource_mut::<Assets<Image>>()
        .add(Image::new_target_texture(
            32,
            32,
            TextureFormat::Rgba8UnormSrgb,
            None,
        ));
    let camera = world
        .spawn((
            Camera3d::default(),
            RenderTarget::Image(target.into()),
            NoIndirectDrawing,
            Transform::from_xyz(0., 0., 6.),
        ))
        .id();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let shared = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    let mut cubes = vec![];
    for x in [-1.5, 0., 1.5] {
        cubes.push(
            world
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(shared.clone()),
                    Transform::from_xyz(x, 0., 0.),
                ))
                .id(),
        );
    }
    let bins = |app: &App| {
        let phases = app
            .sub_app(RenderApp)
            .world()
            .resource::<ViewBinnedRenderPhases<Opaque3d>>();
        let phase = phases
            .get(&RetainedViewEntity::new(camera.into(), None, 0))
            .unwrap();
        let mut sizes: Vec<_> = phase
            .batchable_meshes
            .values()
            .map(|b| b.entities().len())
            .collect();
        sizes.sort_unstable();
        sizes
    };
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(bins(&app), [3]);
    let sphere = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Sphere::default());
    app.world_mut().entity_mut(cubes[0]).insert(Mesh3d(sphere));
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(bins(&app), [1, 2]);
}
