//! Core3d distance fog and its session-only live shader preview.

use std::{
    sync::{mpsc, Arc, Mutex},
    time::Instant,
};

use arcana_project::{EntityId, Fog};
use bevy::{
    core_pipeline::core_3d::graph::{Core3d, Node3d},
    prelude::*,
    render::{
        camera::TemporalJitter,
        render_graph::{
            NodeRunError, RenderGraph, RenderGraphApp, RenderGraphContext, RenderLabel, ViewNode,
            ViewNodeRunner,
        },
        render_resource::{BindGroupLayout, ShaderType, TextureUsages, UniformBuffer},
        renderer::{RenderContext, RenderDevice, RenderQueue},
        view::{ExtractedView, ViewDepthTexture, ViewTarget},
        Extract, ExtractSchedule, Render, RenderApp, RenderSet,
    },
};

use crate::{
    depth_effect::{self, Variants},
    sun_shafts::SunShaftsLabel,
};

const BUNDLED: &str = include_str!("fog.wgsl");
const MAX_SOURCE_BYTES: usize = 64 * 1024;
const UNIFORMS: &str = r"
struct Params {
    view_from_clip: mat4x4<f32>,
    viewport: vec4<f32>,
    color: vec3<f32>,
    density: f32,
    start_distance: f32,
};
@group(0) @binding(0) var<uniform> params: Params;
";

/// The active authored fog and the ID of its owning entity.
#[derive(Clone, Default, PartialEq, Resource)]
pub struct ActiveFog(pub Option<(EntityId, Fog)>);

/// Session-only editable WGSL; invalid edits keep the last working shader.
#[derive(Clone, Default, Resource)]
pub struct LiveFogShader(Arc<Mutex<LiveState>>);

#[derive(Default)]
struct LiveState {
    revision: u64,
    accepted: Option<(EntityId, String)>,
    pending: Option<ShaderRequest>,
    busy: bool,
}

struct ShaderRequest {
    id: EntityId,
    source: Option<String>,
    deadline: Instant,
    reply: mpsc::Sender<Result<(), String>>,
}

impl LiveFogShader {
    /// The accepted preview for this entity, or the bundled shader.
    pub fn source(&self, id: EntityId) -> Result<String, String> {
        let state = self.0.lock().map_err(|err| err.to_string())?;
        Ok(match &state.accepted {
            Some((active, source)) if *active == id => source.clone(),
            _ => BUNDLED.into(),
        })
    }

    /// Queue a replacement shader, or reset to the bundled shader with `None`.
    pub fn submit_with_deadline(
        &self,
        id: EntityId,
        source: Option<String>,
        deadline: Instant,
        reply: mpsc::Sender<Result<(), String>>,
    ) {
        let Ok(mut state) = self.0.lock() else {
            let _ = reply.send(Err("Live Fog shader is unavailable.".into()));
            return;
        };
        if state.busy || state.pending.is_some() {
            let _ = reply.send(Err("A Fog shader request is already pending.".into()));
        } else {
            state.pending = Some(ShaderRequest {
                id,
                source,
                deadline,
                reply,
            });
        }
    }

    /// Drop the preview and invalidate queued work when changing scenes.
    pub fn clear(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.revision = state.revision.wrapping_add(1);
            state.accepted = None;
            if let Some(request) = state.pending.take() {
                let _ = request
                    .reply
                    .send(Err("The active Fog scene changed.".into()));
            }
        }
    }
}

/// Installs depth-based distance fog on Core3d cameras.
pub struct FogPlugin;
pub use FogPlugin as FogRenderPlugin;

impl Plugin for FogPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActiveFog>()
            .init_resource::<LiveFogShader>();
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<LivePipelines>()
            .add_systems(ExtractSchedule, extract)
            .add_systems(Render, apply_live_shader.in_set(RenderSet::Prepare))
            .add_render_graph_node::<ViewNodeRunner<FogNode>>(Core3d, FogLabel)
            .add_render_graph_edges(Core3d, (Node3d::EndMainPass, FogLabel, Node3d::Tonemapping));
        app.add_systems(PostUpdate, enable_camera_depth_sampling);
    }

    fn finish(&self, app: &mut App) {
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.init_resource::<Pipelines>();
            let mut graph = render_app.world_mut().resource_mut::<RenderGraph>();
            if let Some(core) = graph.get_sub_graph_mut(Core3d) {
                if core.get_node_state(SunShaftsLabel).is_ok() {
                    core.add_node_edge(FogLabel, SunShaftsLabel);
                }
                for label in [Node3d::Taa, Node3d::MotionBlur, Node3d::Bloom] {
                    if core.get_node_state(label.clone()).is_ok() {
                        core.add_node_edge(FogLabel, label);
                    }
                }
            }
        }
    }
}

fn enable_camera_depth_sampling(active: Res<ActiveFog>, mut cameras: Query<&mut Camera3d>) {
    if active.0.as_ref().is_none_or(|(_, fog)| !fog.enabled) {
        return;
    }
    for mut camera in &mut cameras {
        if !TextureUsages::from(camera.depth_texture_usages)
            .contains(TextureUsages::TEXTURE_BINDING)
        {
            depth_effect::enable_depth_sampling(&mut camera);
        }
    }
}

fn extract(
    mut commands: Commands,
    active: Extract<Res<ActiveFog>>,
    live: Extract<Res<LiveFogShader>>,
) {
    commands.insert_resource((*active).clone());
    commands.insert_resource((*live).clone());
}

#[derive(ShaderType)]
struct Params {
    view_from_clip: Mat4,
    viewport: Vec4,
    color: Vec3,
    density: f32,
    start_distance: f32,
}

#[derive(Resource)]
struct Pipelines {
    layouts: [BindGroupLayout; 2],
    bundled: Variants,
}

impl FromWorld for Pipelines {
    fn from_world(world: &mut World) -> Self {
        let device = world.resource::<RenderDevice>();
        let layouts = depth_effect::layouts(device, Params::min_size());
        let bundled =
            build_variants(device, &layouts, BUNDLED).expect("bundled Fog shader is valid");
        Self { layouts, bundled }
    }
}

fn build_variants(
    device: &RenderDevice,
    layouts: &[BindGroupLayout; 2],
    source: &str,
) -> Result<Variants, String> {
    depth_effect::build_variants(
        device.wgpu_device(),
        layouts,
        &format!("{UNIFORMS}\n{source}"),
        wgpu::BlendState::ALPHA_BLENDING,
    )
}

#[derive(Default, Resource)]
struct LivePipelines {
    revision: u64,
    accepted: Option<(EntityId, Variants)>,
}

fn apply_live_shader(
    active: Res<ActiveFog>,
    live: Res<LiveFogShader>,
    pipelines: Res<Pipelines>,
    device: Res<RenderDevice>,
    mut runtime: ResMut<LivePipelines>,
) {
    let Ok(mut state) = live.0.lock() else {
        return;
    };
    let revision = state.revision;
    if runtime.revision != revision {
        runtime.revision = revision;
        runtime.accepted = None;
    }
    let Some(request) = state.pending.take() else {
        return;
    };
    state.busy = true;
    drop(state);

    let result = if Instant::now() >= request.deadline {
        Err("Timed out before compiling the Fog shader.".into())
    } else if active.0.as_ref().map(|(id, _)| id) != Some(&request.id) {
        Err("This entity does not own the active Fog.".into())
    } else {
        match &request.source {
            Some(source) if source.is_empty() || source.len() > MAX_SOURCE_BYTES => {
                Err("The shader must contain 1 to 65536 bytes.".into())
            }
            Some(source) => build_variants(&device, &pipelines.layouts, source).map(Some),
            None => Ok(None),
        }
    };
    let Ok(mut state) = live.0.lock() else {
        let _ = request
            .reply
            .send(Err("Live Fog shader is unavailable.".into()));
        return;
    };
    state.busy = false;
    let result = match result {
        _ if state.revision != revision => Err("The active Fog scene changed.".into()),
        _ if Instant::now() >= request.deadline => Err("Timed out applying the Fog shader.".into()),
        Ok(variants) => {
            runtime.accepted = variants.map(|variants| (request.id.clone(), variants));
            state.accepted = request.source.map(|source| (request.id, source));
            Ok(())
        }
        Err(error) => Err(error),
    };
    let _ = request.reply.send(result);
}

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
pub(crate) struct FogLabel;

#[derive(Default)]
struct FogNode;

impl ViewNode for FogNode {
    type ViewQuery = (
        &'static ExtractedView,
        &'static ViewTarget,
        &'static ViewDepthTexture,
        Option<&'static TemporalJitter>,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (view, target, depth, jitter): bevy::ecs::query::QueryItem<'w, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let Some((id, fog)) = world.resource::<ActiveFog>().0.as_ref() else {
            return Ok(());
        };
        if !fog.enabled
            || !depth
                .texture
                .usage()
                .contains(TextureUsages::TEXTURE_BINDING)
        {
            return Ok(());
        }
        let viewport = view.viewport.as_vec4();
        if viewport.z == 0.0 || viewport.w == 0.0 {
            return Ok(());
        }
        let mut clip_from_view = view.clip_from_view;
        if let Some(jitter) = jitter {
            jitter.jitter_projection(&mut clip_from_view, viewport.zw());
        }
        let view_from_clip = clip_from_view.inverse();
        if !view_from_clip.is_finite() {
            return Ok(());
        }

        let pipelines = world.resource::<Pipelines>();
        let live = world.resource::<LivePipelines>();
        let variants = live
            .accepted
            .as_ref()
            .filter(|(active, _)| active == id)
            .map_or(&pipelines.bundled, |(_, variants)| variants);
        let msaa = usize::from(depth.texture.sample_count() > 1);
        let pipeline = &variants[msaa][usize::from(target.is_hdr())];
        let mut uniform = UniformBuffer::from(Params {
            view_from_clip,
            viewport,
            color: Vec3::from_array(fog.color),
            density: fog.density,
            start_distance: fog.start_distance,
        });
        let device = render_context.render_device();
        uniform.write_buffer(device, world.resource::<RenderQueue>());
        let bindings = device.create_bind_group(
            "Fog bind group",
            &pipelines.layouts[msaa],
            &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.binding().unwrap(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth.view()),
                },
            ],
        );
        let mut pass = render_context.begin_tracked_render_pass(wgpu::RenderPassDescriptor {
            label: Some("Arcana distance fog"),
            color_attachments: &[Some(target.get_unsampled_color_attachment())],
            ..Default::default()
        });
        pass.set_viewport(viewport.x, viewport.y, viewport.z, viewport.w, 0.0, 1.0);
        pass.set_render_pipeline(pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{
        app::PluginsState,
        core_pipeline::tonemapping::Tonemapping,
        render::{
            camera::{RenderTarget, Viewport},
            gpu_readback::{Readback, ReadbackComplete},
            pipelined_rendering::PipelinedRenderingPlugin,
            render_resource::{Extent3d, Maintain, TextureDimension, TextureFormat},
            RenderPlugin,
        },
        window::ExitCondition,
        winit::WinitPlugin,
    };
    use std::time::Duration;

    #[derive(Default, Resource)]
    struct Frame(Vec<u8>);

    fn capture(app: &mut App) -> Vec<u8> {
        for _ in 0..6 {
            app.update();
            app.sub_app(RenderApp)
                .world()
                .resource::<RenderDevice>()
                .poll(Maintain::Wait);
        }
        assert_eq!(app.world().resource::<Frame>().0.len(), 64 * 64 * 4);
        app.world().resource::<Frame>().0.clone()
    }

    fn edit(app: &mut App, id: &EntityId, source: Option<&str>) -> Result<(), String> {
        let (reply, receiver) = mpsc::channel();
        app.world()
            .resource::<LiveFogShader>()
            .submit_with_deadline(
                id.clone(),
                source.map(str::to_owned),
                Instant::now() + Duration::from_secs(20),
                reply,
            );
        app.update();
        receiver.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    fn pixel(frame: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * 64 + x) * 4;
        [frame[i + 2], frame[i + 1], frame[i], frame[i + 3]]
    }

    #[test]
    #[ignore = "requires a wgpu adapter; runs headless with a software Vulkan adapter"]
    fn offscreen_fog_distance_viewport_and_live_rollback() {
        let id = EntityId("fog".into());
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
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
                .disable::<PipelinedRenderingPlugin>(),
        )
        .add_plugins(FogPlugin)
        .init_resource::<Frame>();
        while app.plugins_state() == PluginsState::Adding {
            std::thread::yield_now();
        }
        app.finish();
        app.cleanup();

        let mut output = Image::new_fill(
            Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[0; 4],
            TextureFormat::Bgra8UnormSrgb,
            default(),
        );
        output.texture_descriptor.usage |=
            TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
        let output = app.world_mut().resource_mut::<Assets<Image>>().add(output);
        let camera = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                Camera {
                    target: RenderTarget::Image(output.clone()),
                    clear_color: Color::srgb(0.0, 0.2, 0.0).into(),
                    viewport: Some(Viewport {
                        physical_position: UVec2::new(12, 12),
                        physical_size: UVec2::new(48, 40),
                        ..default()
                    }),
                    ..default()
                },
                Msaa::Sample4,
                Tonemapping::None,
            ))
            .id();
        app.world_mut().spawn(Readback::texture(output)).observe(
            |event: Trigger<ReadbackComplete>, mut frame: ResMut<Frame>| {
                frame.0.clone_from(&event.event().0);
            },
        );
        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::new(1.0, 1.0, 0.1));
        let material = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: Color::srgb(0.0, 0.0, 1.0),
                unlit: true,
                ..default()
            });
        for (x, z) in [(-0.65, -2.0), (2.1, -7.0)] {
            app.world_mut().spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_xyz(x, 0.0, z),
            ));
        }

        let baseline = capture(&mut app);
        let near = |frame: &[u8]| pixel(frame, 20, 32);
        let far = |frame: &[u8]| pixel(frame, 50, 32);
        let sky = |frame: &[u8]| pixel(frame, 36, 32);
        let outside = |frame: &[u8]| pixel(frame, 4, 32);
        assert_eq!(near(&baseline), [0, 0, 255, 255]);
        assert_eq!(far(&baseline), near(&baseline));
        assert_ne!(sky(&baseline), far(&baseline));

        app.world_mut().resource_mut::<ActiveFog>().0 = Some((
            id.clone(),
            Fog {
                enabled: true,
                color: [1.0, 0.0, 0.0],
                density: 0.25,
                start_distance: 3.0,
            },
        ));
        let fogged = capture(&mut app);
        assert_eq!(near(&fogged), near(&baseline));
        assert_eq!(sky(&fogged), sky(&baseline));
        assert_eq!(outside(&fogged), outside(&baseline));
        assert!((195..225).contains(&far(&fogged)[0]));
        assert!((140..180).contains(&far(&fogged)[2]));

        let green = "@fragment fn fragment() -> @location(0) vec4<f32> { return vec4(0.0, 1.0, 0.0, 1.0); }";
        assert!(edit(&mut app, &id, Some(green)).is_ok());
        let preview = capture(&mut app);
        assert_eq!(far(&preview), [0, 255, 0, 255]);
        assert_eq!(outside(&preview), outside(&baseline));
        assert!(edit(&mut app, &id, Some("@fragment fn fragment(")).is_err());
        assert_eq!(
            app.world()
                .resource::<LiveFogShader>()
                .source(id.clone())
                .unwrap(),
            green
        );
        assert_eq!(capture(&mut app), preview);

        assert!(edit(&mut app, &id, None).is_ok());
        assert_eq!(capture(&mut app), fogged);
        app.world_mut().entity_mut(camera).insert(Msaa::Off);
        let single_sample = capture(&mut app);
        assert_eq!(far(&single_sample), far(&fogged));
        assert_eq!(sky(&single_sample), sky(&baseline));

        assert!(edit(&mut app, &id, Some(green)).is_ok());
        app.world().resource::<LiveFogShader>().clear();
        assert_eq!(capture(&mut app), single_sample);
        assert_eq!(
            app.world().resource::<LiveFogShader>().source(id).unwrap(),
            BUNDLED
        );
    }
}
