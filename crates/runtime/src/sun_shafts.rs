//! Optional Core3d depth-based sun shafts and their session-only live shader.

use std::{
    sync::{mpsc, Arc, Mutex},
    time::Instant,
};

use crate::depth_effect::{self, build_variants, Variants};
use arcana_project::{EntityId, SunShafts};
use bevy::{
    core_pipeline::core_3d::{
        graph::{Core3d, Node3d},
        CORE_3D_DEPTH_FORMAT,
    },
    prelude::*,
    render::{
        render_graph::{
            NodeRunError, RenderGraphApp, RenderGraphContext, RenderLabel, ViewNode, ViewNodeRunner,
        },
        render_resource::{BindGroupLayout, ShaderType, TextureUsages, UniformBuffer},
        renderer::{RenderContext, RenderDevice, RenderQueue},
        view::{ExtractedView, ViewDepthTexture, ViewTarget},
        Extract, ExtractSchedule, Render, RenderApp, RenderSet,
    },
};

const BUNDLED: &str = include_str!("sun_shafts.wgsl");
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::REPLACE,
};

/// Optional active authored effect. The entity identifies the editable material.
#[derive(Clone, Default, PartialEq, Resource)]
pub struct ActiveSunShafts(pub Option<(EntityId, SunShafts)>);

#[derive(Clone, Default, Resource)]
pub struct LiveSunShaftsShader(Arc<Mutex<LiveState>>);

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

impl LiveSunShaftsShader {
    pub fn source(&self, id: EntityId) -> Result<String, String> {
        let shared = self.0.lock().map_err(|err| err.to_string())?;
        Ok(match &shared.accepted {
            Some((active, source)) if *active == id => source.clone(),
            _ => BUNDLED.into(),
        })
    }

    pub fn submit_with_deadline(
        &self,
        id: EntityId,
        source: Option<String>,
        deadline: Instant,
        reply: mpsc::Sender<Result<(), String>>,
    ) {
        let Ok(mut shared) = self.0.lock() else {
            let _ = reply.send(Err("Live SunShafts shader is unavailable.".into()));
            return;
        };
        if shared.busy || shared.pending.is_some() {
            let _ = reply.send(Err("A SunShafts shader request is already pending.".into()));
        } else {
            shared.pending = Some(ShaderRequest {
                id,
                source,
                deadline,
                reply,
            });
        }
    }

    /// Drop the session override and invalidate work from a previous scene.
    pub fn clear(&self) {
        if let Ok(mut shared) = self.0.lock() {
            shared.revision = shared.revision.wrapping_add(1);
            shared.accepted = None;
            if let Some(request) = shared.pending.take() {
                let _ = request
                    .reply
                    .send(Err("The active SunShafts scene changed.".into()));
            }
        }
    }
}

pub struct SunShaftsRenderPlugin;

impl Plugin for SunShaftsRenderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActiveSunShafts>()
            .init_resource::<LiveSunShaftsShader>();
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<LivePipelines>()
            .add_systems(ExtractSchedule, extract)
            .add_systems(Render, apply_live_shader.in_set(RenderSet::Prepare))
            .add_render_graph_node::<ViewNodeRunner<SunShaftsNode>>(Core3d, SunShaftsLabel)
            .add_render_graph_edges(
                Core3d,
                (Node3d::EndMainPass, SunShaftsLabel, Node3d::Tonemapping),
            );
        app.add_systems(PostUpdate, enable_depth_sampling);
    }

    fn finish(&self, app: &mut App) {
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.init_resource::<Pipelines>();
        }
    }
}

fn enable_depth_sampling(active: Res<ActiveSunShafts>, mut cameras: Query<&mut Camera3d>) {
    if active.0.as_ref().is_none_or(|(_, effect)| !effect.enabled) {
        return;
    }
    // Allocation is controlled by Core3d. Retain any other usage flags; leaving
    // sampling enabled when the effect is toggled off avoids a reallocation.
    for mut camera in &mut cameras {
        let usage = TextureUsages::from(camera.depth_texture_usages);
        if !usage.contains(TextureUsages::TEXTURE_BINDING) {
            depth_effect::enable_depth_sampling(&mut camera);
        }
    }
}

fn extract(
    mut commands: Commands,
    active: Extract<Res<ActiveSunShafts>>,
    live: Extract<Res<LiveSunShaftsShader>>,
) {
    commands.insert_resource((*active).clone());
    commands.insert_resource((*live).clone());
}

#[allow(dead_code)] // ShaderType layout assertions.
mod uniform {
    use super::*;

    #[derive(ShaderType)]
    pub struct Params {
        pub viewport: Vec4,
        pub sun: Vec4,
        pub tint: Vec4,
    }
}
use uniform::Params;

#[derive(Resource)]
struct Pipelines {
    layouts: [BindGroupLayout; 2],
    bundled: Variants,
}

impl FromWorld for Pipelines {
    fn from_world(world: &mut World) -> Self {
        let device = world.resource::<RenderDevice>();
        let layouts = depth_effect::layouts(device, Params::min_size());
        let bundled = build_variants(device.wgpu_device(), &layouts, BUNDLED, BLEND)
            .expect("bundled SunShafts shader must compile");
        Self { layouts, bundled }
    }
}

#[derive(Default, Resource)]
struct LivePipelines(Option<(u64, EntityId, Variants)>);

fn apply_live_shader(
    live: Res<LiveSunShaftsShader>,
    active: Res<ActiveSunShafts>,
    mut custom: ResMut<LivePipelines>,
    pipelines: Res<Pipelines>,
    device: Res<RenderDevice>,
) {
    let (request, revision) = {
        let Ok(mut shared) = live.0.lock() else {
            return;
        };
        if custom
            .0
            .as_ref()
            .is_some_and(|(revision, _, _)| *revision != shared.revision)
        {
            custom.0 = None;
        }
        let Some(request) = shared.pending.take() else {
            return;
        };
        shared.busy = true;
        (request, shared.revision)
    };
    let result = if Instant::now() >= request.deadline {
        Err("SunShafts shader request expired.".into())
    } else if active.0.as_ref().is_none_or(|(id, _)| *id != request.id) {
        Err("The SunShafts material is no longer active.".into())
    } else {
        request
            .source
            .as_deref()
            .map(|source| build_variants(device.wgpu_device(), &pipelines.layouts, source, BLEND))
            .transpose()
    };

    let Ok(mut shared) = live.0.lock() else {
        return;
    };
    let result = match result {
        Ok(_) if revision != shared.revision => Err("The active SunShafts scene changed.".into()),
        Ok(_) if Instant::now() >= request.deadline => {
            Err("SunShafts shader request expired.".into())
        }
        Ok(candidate) => {
            custom.0 = candidate.map(|variants| (revision, request.id.clone(), variants));
            shared.accepted = request.source.map(|source| (request.id, source));
            Ok(())
        }
        Err(error) => Err(error),
    };
    shared.busy = false;
    let _ = request.reply.send(result);
}

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
pub(crate) struct SunShaftsLabel;

#[derive(Default)]
struct SunShaftsNode;

impl ViewNode for SunShaftsNode {
    type ViewQuery = (
        &'static ExtractedView,
        &'static ViewDepthTexture,
        &'static ViewTarget,
    );

    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        context: &mut RenderContext<'w>,
        (view, depth, target): bevy::ecs::query::QueryItem<'w, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let Some((id, settings)) = &world.resource::<ActiveSunShafts>().0 else {
            return Ok(());
        };
        if !settings.enabled
            || settings.intensity <= 0.0
            || depth.texture.format() != CORE_3D_DEPTH_FORMAT
            || !depth
                .texture
                .usage()
                .contains(TextureUsages::TEXTURE_BINDING)
        {
            return Ok(());
        }

        // The sun is infinitely distant: only the view rotation matters, not camera position.
        let direction = Vec3::from(settings.direction).normalize_or_zero();
        let view_from_world = view.world_from_view.compute_matrix().inverse();
        let clip = view.clip_from_view * (view_from_world * direction.extend(0.0));
        // Behind the camera, orthographic, or a degenerate projection.
        if clip.w <= 1e-4 || !clip.is_finite() {
            return Ok(());
        }
        let sun_uv = clip.truncate().truncate() / clip.w * Vec2::new(0.5, -0.5) + Vec2::splat(0.5);
        let viewport = view.viewport.as_vec4();
        let dimensions = viewport.zw();
        if dimensions.min_element() <= 0.0 {
            return Ok(());
        }
        let nearest = sun_uv.clamp(Vec2::ZERO, Vec2::ONE);
        if ((sun_uv - nearest) * Vec2::new(dimensions.x / dimensions.y, 1.0)).length()
            >= settings.radius
        {
            return Ok(());
        }
        let hdr = usize::from(target.is_hdr());
        let msaa = usize::from(depth.texture.sample_count() > 1);
        let pipelines = world.resource::<Pipelines>();
        let custom = world.resource::<LivePipelines>();
        let revision = world
            .resource::<LiveSunShaftsShader>()
            .0
            .lock()
            .ok()
            .map(|state| state.revision);
        let variants = custom
            .0
            .as_ref()
            .filter(|(stamp, entity, _)| Some(*stamp) == revision && entity == id)
            .map_or(&pipelines.bundled, |(_, _, variants)| variants);

        let device = world.resource::<RenderDevice>();
        let mut uniform = UniformBuffer::from(Params {
            viewport,
            sun: sun_uv.extend(settings.radius).extend(settings.intensity),
            tint: Vec3::from(settings.color).extend(0.0),
        });
        uniform.write_buffer(device, world.resource::<RenderQueue>());
        let group = device.create_bind_group(
            "arcana_sun_shafts",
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
        let mut pass = context.begin_tracked_render_pass(wgpu::RenderPassDescriptor {
            label: Some("arcana_sun_shafts"),
            color_attachments: &[Some(target.get_unsampled_color_attachment())],
            ..Default::default()
        });
        pass.set_viewport(viewport.x, viewport.y, viewport.z, viewport.w, 0.0, 1.0);
        pass.set_render_pipeline(&variants[msaa][hdr]);
        pass.set_bind_group(0, &group, &[]);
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
            camera::RenderTarget,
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
        for _ in 0..10 {
            app.update();
            app.sub_app(RenderApp)
                .world()
                .resource::<RenderDevice>()
                .poll(Maintain::Wait);
        }
        assert_eq!(app.world().resource::<Frame>().0.len(), 64 * 64 * 4);
        app.world().resource::<Frame>().0.clone()
    }

    fn edit(
        app: &mut App,
        id: &EntityId,
        source: Option<&str>,
        deadline: Instant,
    ) -> Result<(), String> {
        let (reply, receiver) = mpsc::channel();
        app.world()
            .resource::<LiveSunShaftsShader>()
            .submit_with_deadline(id.clone(), source.map(str::to_owned), deadline, reply);
        app.update();
        receiver.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    #[test]
    #[ignore = "requires a wgpu adapter; runs headless with a software Vulkan adapter"]
    fn offscreen_sun_shafts_occlusion_preview_rollback_and_reset() {
        fn deadline() -> Instant {
            Instant::now() + Duration::from_secs(20)
        }
        let id = EntityId("sun".into());
        let effect = SunShafts {
            direction: [0.0, 0.0, -1.0],
            ..default()
        };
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
        .add_plugins(SunShaftsRenderPlugin)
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
                    clear_color: Color::BLACK.into(),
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
        let baseline = capture(&mut app);
        app.insert_resource(ActiveSunShafts(Some((id.clone(), effect.clone()))));
        let clear = capture(&mut app);
        let red = |frame: &[u8], x: usize, y: usize| frame[(y * 64 + x) * 4 + 2];
        assert!(red(&clear, 32, 32) > red(&baseline, 32, 32) + 100);
        assert_eq!(red(&clear, 0, 0), red(&baseline, 0, 0));

        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::new(0.25, 1.0, 0.1));
        let material = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: Color::BLACK,
                unlit: true,
                ..default()
            });
        app.world_mut().spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::from_xyz(0.0, 0.0, -2.0),
        ));
        let occluded = capture(&mut app);
        assert!(
            red(&occluded, 32, 32) < red(&clear, 32, 32) / 4,
            "center was not occluded: {} vs {}",
            red(&occluded, 32, 32),
            red(&clear, 32, 32),
        );
        // The stencil only moderates nearby rays; it is not a whole-screen fade.
        assert!(red(&occluded, 43, 32) > red(&baseline, 43, 32) + 10);

        let source = "@fragment fn fragment() -> @location(0) vec4<f32> { return vec4(0.0, 1.0, 0.0, 0.0); }";
        assert!(edit(&mut app, &id, Some(source), deadline()).is_ok());
        let green = capture(&mut app);
        assert!(green[1] > occluded[1] + 100);
        // Syntactically valid but incompatible with the pipeline layout.
        let bad = "@group(1) @binding(0) var<uniform> color: vec4<f32>;\n@fragment fn fragment() -> @location(0) vec4<f32> { return color; }";
        assert!(edit(&mut app, &id, Some(bad), deadline()).is_err());
        assert!(edit(&mut app, &id, None, Instant::now()).is_err());
        assert_eq!(
            app.world()
                .resource::<LiveSunShaftsShader>()
                .source(id.clone())
                .unwrap(),
            source,
        );
        assert_eq!(capture(&mut app), green);
        assert!(edit(&mut app, &id, None, deadline()).is_ok());
        assert_eq!(capture(&mut app), occluded);

        app.world_mut().get_mut::<Camera>(camera).unwrap().hdr = true;
        app.world_mut().entity_mut(camera).insert(Msaa::Off);
        let hdr = capture(&mut app);
        assert!(red(&hdr, 32, 32) < red(&hdr, 43, 32));
        assert!(red(&hdr, 43, 32) > red(&baseline, 43, 32) + 10);
        app.insert_resource(ActiveSunShafts(Some((
            id,
            SunShafts {
                enabled: false,
                ..effect
            },
        ))));
        assert_eq!(capture(&mut app), baseline);
    }
}
