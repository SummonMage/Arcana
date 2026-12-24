//! Shared GPU procedural sky for windowed Studio and Player cameras.

use arcana_project::{CloudMode, SkyClouds, SkyEnvironment};
use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::camera::Exposure;
use bevy::core_pipeline::{
    core_3d::{main_opaque_pass_3d, main_transparent_pass_3d, CORE_3D_DEPTH_FORMAT},
    schedule::{Core3d, Core3dSystems},
    Skybox,
};
use bevy::light::GlobalAmbientLight;
use bevy::pbr::main_transmissive_pass_3d;
use bevy::prelude::*;
use bevy::render::{
    camera::ExtractedCamera,
    extract_component::{
        ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin,
        UniformComponentPlugin,
    },
    render_resource::{binding_types::uniform_buffer, *},
    renderer::{RenderContext, RenderDevice, ViewQuery},
    view::{
        ExtractedView, ViewDepthStencilTexture, ViewTarget, ViewUniform, ViewUniformOffset,
        ViewUniforms,
    },
    Render, RenderApp, RenderSystems,
};
use bevy::shader::Shader;

pub(crate) mod live;
pub use live::LiveSkyShader;

/// The authored sky of the scene currently displayed, or `None` for the default blue sky.
#[derive(Clone, Copy, Debug, Default, PartialEq, Resource)]
pub struct ActiveSky(pub Option<SkyEnvironment>);

/// Draws the procedural sky for cameras selected by [`sync`].
/// Add this after Bevy's rendering and core pipeline plugins.
pub struct SkyRenderPlugin;

const SKY_SHADER: Handle<Shader> = uuid_handle!("93baf040-768e-4f6f-abaf-f5967ca1491b");
const DEFAULT_SKY: SkyEnvironment = SkyEnvironment {
    color: [0.45, 0.69, 0.94],
    clouds: SkyClouds::Legacy(false),
};

fn sun_direction() -> Vec3 {
    Vec3::new(0.26, 0.16, -1.0).normalize()
}

fn spawn_sun(mut commands: Commands) {
    commands.spawn((
        Name::new("Sky Sun"),
        DirectionalLight {
            illuminance: 13_000.0,
            ..default()
        },
        Transform::IDENTITY.looking_to(-sun_direction(), Vec3::Y),
    ));
}

fn disable_implicit_ambient(app: &mut App) {
    let implicit = GlobalAmbientLight::default();
    if app
        .world()
        .get_resource::<GlobalAmbientLight>()
        .is_none_or(|light| {
            light.color == implicit.color && light.brightness == implicit.brightness
        })
    {
        app.insert_resource(GlobalAmbientLight::NONE);
    }
}

impl Plugin for SkyRenderPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        disable_implicit_ambient(app);
        app.add_systems(Startup, spawn_sun);
        load_internal_asset!(app, SKY_SHADER, "sky.wgsl", Shader::from_wgsl);
        app.init_resource::<LiveSkyShader>();
        app.add_plugins((
            ExtractComponentPlugin::<SceneSky>::default(),
            UniformComponentPlugin::<SceneSky>::default(),
        ));
        let render = app.sub_app_mut(RenderApp);
        render
            .init_resource::<SpecializedRenderPipelines<SkyPipeline>>()
            .init_resource::<live::LivePipelines>()
            .add_systems(bevy::render::ExtractSchedule, live::extract)
            .add_systems(
                Render,
                (
                    (live::prepare, prepare_pipelines)
                        .chain()
                        .in_set(RenderSystems::Prepare),
                    prepare_bind_group.in_set(RenderSystems::PrepareBindGroups),
                ),
            )
            .add_systems(
                Core3d,
                draw_sky
                    .in_set(Core3dSystems::MainPass)
                    .after(main_opaque_pass_3d)
                    .before(main_transmissive_pass_3d)
                    .before(main_transparent_pass_3d),
            );
    }

    fn finish(&self, app: &mut App) {
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.init_resource::<SkyPipeline>();
        }
    }
}

mod uniform {
    // ShaderType's layout assertions generate unused `check` functions.
    #![allow(dead_code)]

    use super::*;

    #[derive(Clone, Copy, Component, Debug, ExtractComponent, PartialEq, ShaderType)]
    #[extract_app(RenderApp)]
    #[doc(hidden)]
    pub struct SceneSky {
        // Keep each WGSL member a vec4 so layout is identical across backends.
        pub(super) tint_exposure: Vec4,
        pub(super) cloud_tint_opacity: Vec4,
        pub(super) cloud_shape: Vec4,
        pub(super) cloud_motion: Vec4,
        pub(super) cloud_detail: Vec4,
        pub(super) cloud_axes: Vec4,
        pub(super) cloud_volume: Vec4,
        pub(super) sun: Vec4,
    }
}
#[doc(hidden)]
pub use uniform::SceneSky;

impl SceneSky {
    fn new(settings: SkyEnvironment, seconds: f64) -> Self {
        let mut sky = Self {
            tint_exposure: Vec3::from_array(settings.color)
                .extend(Exposure::default().exposure().recip()),
            cloud_tint_opacity: Vec4::ZERO,
            cloud_shape: Vec4::ZERO,
            cloud_motion: Vec4::ZERO,
            cloud_detail: Vec4::ZERO,
            cloud_axes: Vec4::ZERO,
            cloud_volume: Vec4::ZERO,
            sun: sun_direction().extend(0.0),
        };
        if let Some(clouds) = settings.clouds.settings() {
            sky.cloud_tint_opacity = Vec3::from_array(clouds.color).extend(clouds.density);
            sky.cloud_shape = Vec4::new(
                clouds.coverage,
                clouds.scale,
                clouds.altitude,
                clouds.softness,
            );
            let (sin, cos) = clouds.rotation.to_radians().sin_cos();
            let aspect = 2.0_f32.powf(clouds.stretch * 2.0);
            let axis_x = Vec2::new(cos, sin) / aspect;
            let axis_z = Vec2::new(-sin, cos) * aspect;
            sky.cloud_axes = Vec4::new(axis_x.x, axis_x.y, axis_z.x, axis_z.y);
            sky.cloud_detail = Vec4::new(clouds.detail, clouds.billow, f32::from(clouds.seed), 0.0);
            sky.cloud_volume = Vec4::new(
                if clouds.mode == CloudMode::Volumetric {
                    1.0
                } else {
                    0.0
                },
                clouds.thickness,
                clouds.shadow,
                0.0,
            );
            if clouds.animated {
                let wind = Vec2::from_array(clouds.wind);
                let drift = |axis: Vec2| {
                    // The shader's noise tiles every 256 cells at every octave.
                    // Wrapping in f64 keeps subpixel motion accurate in long sessions.
                    (seconds * f64::from(axis.dot(wind)) * 0.8).rem_euclid(256.0) as f32
                };
                let phase = (seconds * f64::from(clouds.evolution) * 0.45)
                    .rem_euclid(std::f64::consts::TAU);
                sky.cloud_motion = Vec4::new(
                    drift(axis_x),
                    drift(axis_z),
                    phase.sin() as f32,
                    (phase.cos() - 1.0) as f32,
                );
            }
        }
        sky
    }
}

/// Reconcile the active sky with all 3D cameras that don't supply their own skybox.
///
/// Run after scene and camera updates (for example in `PostUpdate`). Motion uses Bevy
/// virtual time, so it follows the app's pause and time scale. No sky textures are baked.
pub fn sync(
    mut commands: Commands,
    active: Option<Res<ActiveSky>>,
    time: Option<Res<Time>>,
    cameras: Query<
        (Entity, Has<Camera3d>, Has<Skybox>, Option<&SceneSky>),
        Or<(With<Camera3d>, With<SceneSky>)>,
    >,
) {
    let settings = active.and_then(|active| active.0).unwrap_or(DEFAULT_SKY);
    let sky = SceneSky::new(settings, time.map_or(0.0, |time| time.elapsed_secs_f64()));
    for (entity, is_3d, has_skybox, previous) in &cameras {
        match (is_3d && !has_skybox).then_some(sky) {
            Some(sky) if previous != Some(&sky) => {
                commands.entity(entity).insert(sky);
            }
            None if previous.is_some() => {
                commands.entity(entity).remove::<SceneSky>();
            }
            _ => {}
        }
    }
}

#[derive(Resource)]
struct SkyPipeline {
    layout: BindGroupLayout,
    layout_descriptor: BindGroupLayoutDescriptor,
}

impl FromWorld for SkyPipeline {
    fn from_world(world: &mut World) -> Self {
        let layout_descriptor = BindGroupLayoutDescriptor::new(
            "arcana_sky_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::VERTEX_FRAGMENT,
                (
                    uniform_buffer::<ViewUniform>(true),
                    uniform_buffer::<SceneSky>(true),
                ),
            ),
        );
        let layout = world
            .resource::<PipelineCache>()
            .get_bind_group_layout(&layout_descriptor);
        Self {
            layout,
            layout_descriptor,
        }
    }
}

impl SpecializedRenderPipeline for SkyPipeline {
    type Key = (TextureFormat, u32);

    fn specialize(&self, (format, samples): Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("arcana_sky".into()),
            layout: vec![self.layout_descriptor.clone()],
            immediate_size: 0,
            vertex: VertexState {
                shader: SKY_SHADER,
                shader_defs: Vec::new(),
                entry_point: Some("vertex".into()),
                buffers: Vec::new(),
                constants: Default::default(),
            },
            fragment: Some(FragmentState {
                shader: SKY_SHADER,
                shader_defs: Vec::new(),
                entry_point: Some("fragment".into()),
                targets: vec![Some(ColorTargetState {
                    format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                constants: Default::default(),
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::Equal),
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState {
                count: samples,
                ..default()
            },
            zero_initialize_workgroup_memory: false,
        }
    }
}

#[derive(Component)]
struct SkyPipelineId {
    bundled: CachedRenderPipelineId,
    key: (TextureFormat, u32),
}

fn prepare_pipelines(
    mut commands: Commands,
    pipeline: Res<SkyPipeline>,
    cache: Res<PipelineCache>,
    mut specialized: ResMut<SpecializedRenderPipelines<SkyPipeline>>,
    views: Query<(Entity, &ViewTarget, &Msaa), (With<ExtractedView>, With<SceneSky>)>,
) {
    for (entity, target, msaa) in &views {
        let key = (target.main_texture_format(), msaa.samples());
        let bundled = specialized.specialize(&cache, &pipeline, key);
        commands
            .entity(entity)
            .insert(SkyPipelineId { bundled, key });
    }
}

#[derive(Resource)]
struct SkyBindGroup(BindGroup);

fn prepare_bind_group(
    mut commands: Commands,
    device: Res<RenderDevice>,
    pipeline: Res<SkyPipeline>,
    views: Res<ViewUniforms>,
    skies: Res<ComponentUniforms<SceneSky>>,
    active: Query<(), With<SkyPipelineId>>,
) {
    if !active.is_empty() {
        if let (Some(views), Some(skies)) = (views.uniforms.binding(), skies.uniforms().binding()) {
            commands.insert_resource(SkyBindGroup(device.create_bind_group(
                "arcana_sky_bindings",
                &pipeline.layout,
                &BindGroupEntries::sequential((views, skies)),
            )));
            return;
        }
    }
    commands.remove_resource::<SkyBindGroup>();
}

fn draw_sky(
    mut context: RenderContext,
    view: ViewQuery<(
        &ExtractedCamera,
        &ViewTarget,
        &ViewDepthStencilTexture,
        &ViewUniformOffset,
        &DynamicUniformIndex<SceneSky>,
        &SkyPipelineId,
        &SceneSky,
    )>,
    cache: Res<PipelineCache>,
    live: Res<live::LivePipelines>,
    group: Option<Res<SkyBindGroup>>,
) {
    let (camera, target, depth, view, sky, id, _) = view.into_inner();
    let (Some(pipeline), Some(group)) = (
        live.get(id.key)
            .or_else(|| cache.get_render_pipeline(id.bundled)),
        group,
    ) else {
        return;
    };
    let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("arcana_sky"),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    if let Some(viewport) = camera.viewport.as_ref() {
        pass.set_camera_viewport(viewport);
    }
    pass.set_render_pipeline(pipeline);
    pass.set_bind_group(0, &group.0, &[view.offset, sky.index()]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::TerrainGround;
    use arcana_project::{
        terrain::{TerrainLayout, TERRAIN_VERSION},
        CloudPreset, CloudSettings, SkyClouds,
    };
    use arcana_terrain::Heightfield;
    use bevy::{
        app::PluginsState,
        camera::{RenderTarget, ScalingMode},
        core_pipeline::tonemapping::Tonemapping,
        render::{
            gpu_readback::{Readback, ReadbackComplete},
            pipelined_rendering::PipelinedRenderingPlugin,
        },
        time::TimeUpdateStrategy,
        window::ExitCondition,
        winit::WinitPlugin,
    };
    use std::time::Duration;

    const CLOUDY: SkyEnvironment = SkyEnvironment {
        color: [0.3, 0.5, 0.9],
        clouds: SkyClouds::Legacy(true),
    };

    fn authored(clouds: CloudSettings) -> SkyEnvironment {
        SkyEnvironment {
            clouds: SkyClouds::Settings(clouds),
            ..CLOUDY
        }
    }

    #[test]
    fn wind_and_evolution_are_independent_and_static_ignores_time() {
        let wind = authored(CloudSettings {
            wind: [0.25, -0.5],
            evolution: 0.0,
            ..default()
        });
        assert_eq!(
            SceneSky::new(wind, 10.0).cloud_motion,
            Vec4::new(2.0, 252.0, 0.0, 0.0)
        );
        let evolution = authored(CloudSettings {
            wind: [0.0; 2],
            ..default()
        });
        assert_ne!(SceneSky::new(evolution, 10.0).cloud_motion.z, 0.0);
        assert_eq!(SceneSky::new(evolution, 10.0).cloud_motion.x, 0.0);
        let static_sky = authored(CloudSettings {
            animated: false,
            ..default()
        });
        assert_eq!(
            SceneSky::new(static_sky, 0.0),
            SceneSky::new(static_sky, 99_999.0)
        );
        let disabled = authored(CloudSettings {
            enabled: false,
            ..default()
        });
        assert_eq!(SceneSky::new(disabled, 10.0).cloud_tint_opacity, Vec4::ZERO);
    }

    #[test]
    fn sync_applies_edits_to_owned_cameras_without_replacing_external_skyboxes() {
        let mut app = App::new();
        app.insert_resource(ActiveSky(Some(CLOUDY)))
            .insert_resource(Time::<()>::default())
            .add_systems(Update, sync);
        let first = app.world_mut().spawn(Camera3d::default()).id();
        let external = app
            .world_mut()
            .spawn((Camera3d::default(), Skybox::default()))
            .id();
        app.update();
        let original = *app.world().get::<SceneSky>(first).unwrap();
        assert_eq!(original, SceneSky::new(CLOUDY, 0.0));
        assert!(app.world().get::<SceneSky>(external).is_none());
        let late_camera = app.world_mut().spawn(Camera3d::default()).id();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(1));
        app.update();
        let updated = app.world().get::<SceneSky>(first).unwrap();
        assert_ne!(*updated, original);
        assert_eq!(Some(updated), app.world().get::<SceneSky>(late_camera));
        app.world_mut().entity_mut(first).insert(Skybox::default());
        app.world_mut().entity_mut(late_camera).remove::<Camera3d>();
        app.update();
        assert!(app.world().get::<SceneSky>(first).is_none());
        assert!(app.world().get::<SceneSky>(late_camera).is_none());
        app.world_mut().entity_mut(first).remove::<Skybox>();
        app.update();
        assert!(app.world().get::<SceneSky>(first).is_some());
        app.world_mut().resource_mut::<ActiveSky>().0 = None;
        app.update();
        assert_eq!(
            app.world().get::<SceneSky>(first),
            Some(&SceneSky::new(DEFAULT_SKY, 1.0))
        );
        assert!(app.world().get::<Skybox>(external).is_some());
    }

    #[test]
    fn default_sun_matches_the_sky_and_preserves_custom_lights() {
        let mut app = App::new();
        app.init_resource::<GlobalAmbientLight>()
            .add_systems(Startup, spawn_sun)
            .add_systems(Update, sync);
        disable_implicit_ambient(&mut app);
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        let custom = app
            .world_mut()
            .spawn(DirectionalLight {
                illuminance: 1_234.0,
                ..default()
            })
            .id();
        app.update();
        app.update();

        let world = app.world_mut();
        assert_eq!(world.resource::<GlobalAmbientLight>().brightness, 0.0);
        assert_eq!(
            world.get::<DirectionalLight>(custom).unwrap().illuminance,
            1_234.0
        );
        let sky = *world.get::<SceneSky>(camera).unwrap();
        assert_eq!(sky, SceneSky::new(DEFAULT_SKY, 0.0));
        let mut lights = world.query::<(Entity, &DirectionalLight, &Transform)>();
        assert_eq!(lights.iter(world).count(), 2);
        let (_, sun, transform) = lights
            .iter(world)
            .find(|(entity, ..)| *entity != custom)
            .unwrap();
        assert!(sun.illuminance > 0.0);
        assert!((transform.forward().as_vec3() + sky.sun.truncate()).length() < 1e-6);

        app.insert_resource(GlobalAmbientLight {
            brightness: 120.0,
            ..default()
        });
        disable_implicit_ambient(&mut app);
        assert_eq!(
            app.world().resource::<GlobalAmbientLight>().brightness,
            120.0
        );
    }

    #[derive(Resource, Default)]
    struct Frame(Vec<u8>);

    const IMAGE_SIZE: u32 = 256;

    fn capture(app: &mut App) -> Vec<u8> {
        for _ in 0..12 {
            app.update();
            app.sub_app(RenderApp)
                .world()
                .resource::<RenderDevice>()
                .poll(PollType::wait_indefinitely())
                .expect("wait for frame readback");
        }
        let frame = &app.world().resource::<Frame>().0;
        assert_eq!(frame.len(), (IMAGE_SIZE * IMAGE_SIZE * 4) as usize);
        frame.clone()
    }

    fn offscreen_app() -> App {
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                })
                .disable::<WinitPlugin>()
                .disable::<PipelinedRenderingPlugin>(),
        )
        .add_plugins(SkyRenderPlugin)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            200,
        )))
        .init_resource::<Frame>()
        .add_systems(PostUpdate, sync);

        while app.plugins_state() == PluginsState::Adding {
            std::thread::yield_now();
        }
        app.finish();
        app.cleanup();
        app
    }

    fn readback_target(app: &mut App) -> RenderTarget {
        // Each 256-pixel BGRA row is aligned for wgpu readback.
        let mut image = Image::new_fill(
            Extent3d {
                width: IMAGE_SIZE,
                height: IMAGE_SIZE,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[0; 4],
            TextureFormat::Bgra8UnormSrgb,
            default(),
        );
        image.texture_descriptor.usage |=
            TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut()
            .spawn(Readback::texture(image.clone()))
            .observe(|event: On<ReadbackComplete>, mut frame: ResMut<Frame>| {
                frame.0.clone_from(&event.event().data);
            });
        RenderTarget::from(image)
    }

    #[test]
    #[ignore = "requires a wgpu adapter; runs headless with a software Vulkan adapter"]
    fn offscreen_terrain_sky_fill_lights_slopes_without_ambient() {
        let mut app = offscreen_app();
        let target = readback_target(&mut app);
        app.world_mut().spawn((
            Camera3d::default(),
            target,
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::FixedVertical {
                    viewport_height: 16.0,
                },
                ..OrthographicProjection::default_3d()
            }),
            Transform::from_xyz(8.0, 16.0, 8.0).looking_to(Vec3::NEG_Y, Vec3::NEG_Z),
        ));
        let layout = TerrainLayout {
            version: TERRAIN_VERSION,
            cells_x: 16,
            cells_z: 16,
            chunk_cells: 16,
            spacing_mm: 1000,
        };
        let samples = (0..=layout.cells_z)
            .flat_map(|z| [i32::from(z.min(layout.cells_z - z)) * 500; 17])
            .collect();
        let heightfield = Heightfield::new(layout, samples).unwrap();
        let terrain = TerrainGround::from_heightfield(heightfield, [0.0; 3]);
        let mesh = terrain.render_chunks().next().unwrap();
        let world = app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let mut unfilled_material = terrain.render_material();
        unfilled_material.emissive = LinearRgba::BLACK;
        let material = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(unfilled_material);
        world.spawn((Mesh3d(mesh), MeshMaterial3d(material.clone())));
        assert_eq!(world.resource::<GlobalAmbientLight>().brightness, 0.0);

        let without_fill = capture(&mut app);
        *app.world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .get_mut(&material)
            .unwrap() = terrain.render_material();
        // Compare interior patches of the same slopes, away from the ridge seam.
        fn green_patch(frame: &[u8], center_y: usize) -> f32 {
            let size = IMAGE_SIZE as usize;
            let sum: u32 = (center_y - 8..center_y + 8)
                .flat_map(|y| (size / 2 - 8..size / 2 + 8).map(move |x| (y * size + x) * 4 + 1))
                .map(|i| u32::from(frame[i]))
                .sum();
            sum as f32 / 256.0
        }
        let slopes = |frame: &[u8]| (green_patch(frame, 64), green_patch(frame, 192));
        let (sun, shade) = slopes(&without_fill);
        // Allow the changed material to reach the render world.
        let (filled_sun, filled_shade) = (0..12)
            .map(|_| slopes(&capture(&mut app)))
            .find(|(_, lower)| {
                // A clear sky pixel (~140) while the mesh pipeline compiles is not terrain.
                *lower < 110.0 && *lower > shade + 5.0
            })
            .unwrap_or_else(|| {
                panic!(
                    "fill must visibly lift the shaded slope; baseline {sun}/{shade}, final {:?}",
                    slopes(&capture(&mut app))
                )
            });
        eprintln!("green (upper, lower): no fill ({sun:.1}, {shade:.1}), fill ({filled_sun:.1}, {filled_shade:.1})");
        assert!(filled_sun >= sun, "fill must not darken the other slope");
    }

    #[test]
    #[ignore = "requires a wgpu adapter; runs headless with a software Vulkan adapter"]
    fn offscreen_sky_renders_layered_and_volumetric_clouds() {
        let mut app = offscreen_app();
        app.world_mut().insert_resource(ActiveSky(Some(CLOUDY)));
        let target = readback_target(&mut app);
        let camera = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                target,
                Msaa::Sample4,
                Tonemapping::None,
                Transform::from_rotation(Quat::from_rotation_x(0.7)),
            ))
            .id();
        let animated = capture(&mut app);
        assert_ne!(animated, capture(&mut app));

        app.world_mut().resource_mut::<ActiveSky>().0 = Some(authored(CloudSettings {
            animated: false,
            ..default()
        }));
        let stationary = capture(&mut app);
        assert_eq!(stationary, capture(&mut app));
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(SkyEnvironment {
            clouds: SkyClouds::Legacy(false),
            ..CLOUDY
        });
        let clear = capture(&mut app);
        assert_ne!(stationary, clear);

        let mut volume = CloudSettings {
            animated: false,
            mode: CloudMode::Volumetric,
            ..default()
        };
        volume.apply_preset(CloudPreset::Cumulus);
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(authored(volume));
        let cumulus = capture(&mut app);
        assert_ne!(cumulus, clear, "the volume must be visible");
        assert_ne!(cumulus, stationary, "3D must differ from the flat layer");
        assert_eq!(cumulus, capture(&mut app), "animation can be disabled");
        app.world_mut()
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation
            .x = 55.0;
        assert_ne!(
            cumulus,
            capture(&mut app),
            "camera translation shifts the volume"
        );
        app.world_mut()
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation
            .x = 0.0;

        volume.thickness = 0.25;
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(authored(volume));
        let thin = capture(&mut app);
        assert_ne!(thin, cumulus, "thickness changes the volume profile");
        volume.shadow = 0.0;
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(authored(volume));
        assert_ne!(
            thin,
            capture(&mut app),
            "shading changes the cloud interior"
        );

        volume.apply_preset(CloudPreset::Cirrus);
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(authored(volume));
        let cirrus = capture(&mut app);
        assert_ne!(cirrus, cumulus, "shape presets change rendered clouds");
        assert_ne!(cirrus, clear);
        volume.seed = 107;
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(authored(volume));
        assert_ne!(cirrus, capture(&mut app), "seed changes the cloud pattern");
        volume.animated = true;
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(authored(volume));
        assert_ne!(capture(&mut app), capture(&mut app), "volumes can animate");
        app.world_mut()
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation
            .y = 500.0;
        assert_eq!(
            capture(&mut app),
            clear,
            "the camera can fly above the layer"
        );

        fn preview(app: &mut App, source: Option<String>) -> Result<(), String> {
            let (tx, rx) = std::sync::mpsc::channel();
            app.world().resource::<LiveSkyShader>().submit(source, tx);
            app.update();
            rx.try_recv().expect("render world acknowledged preview")
        }

        let bundled = app.world().resource::<LiveSkyShader>().source();
        let example = arcana_project::Scene::from_json(include_str!(
            "../../../examples/scene-plugin/project/scenes/main.scene.json"
        ))
        .unwrap();
        let mut baseline = SkyEnvironment::from_scene(&example).unwrap();
        let SkyClouds::Settings(mut clouds) = baseline.clouds else {
            panic!("example should use authored clouds");
        };
        clouds.animated = false;
        baseline.clouds = SkyClouds::Settings(clouds);
        *app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::from_xyz(0.0, 2.0, 0.0).looking_to(Vec3::new(1.0, 0.08, 0.0), Vec3::Y);
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(SkyEnvironment {
            clouds: SkyClouds::Legacy(false),
            ..baseline
        });
        let clear_horizon = capture(&mut app);
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(baseline);
        assert_ne!(
            capture(&mut app),
            clear_horizon,
            "example clouds are visible"
        );

        // Match the shallow-angle banding repro; it preceded the final size edit.
        clouds.scale = 1.1;
        clouds.thickness = 0.55;
        baseline.clouds = SkyClouds::Settings(clouds);
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(baseline);
        let fine = capture(&mut app);
        let coarse = bundled.replace(
            "mix(base_step, min(base_step, max_distance / 384.0), distant)",
            "base_step",
        );
        preview(&mut app, Some(coarse)).expect("coarse reference compiles");
        let striped = capture(&mut app);
        // Scanlines produce large vertical second differences (successive rows
        // alternate). Ignore the clear half of the frame and the horizon edge.
        fn row_variation(frame: &[u8]) -> u32 {
            let stride = IMAGE_SIZE as usize * 4;
            (1..IMAGE_SIZE as usize / 2)
                .flat_map(|y| (1..IMAGE_SIZE as usize - 1).map(move |x| y * stride + x * 4 + 2))
                .map(|i| {
                    (i32::from(frame[i - stride]) + i32::from(frame[i + stride])
                        - 2 * i32::from(frame[i]))
                    .unsigned_abs()
                })
                .sum()
        }
        let (fine_variation, coarse_variation) = (row_variation(&fine), row_variation(&striped));
        assert!(
            fine_variation < coarse_variation,
            "adaptive sampling should reduce scanlines: {fine_variation} vs {coarse_variation}"
        );
        *app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::from_rotation(Quat::from_rotation_x(0.7));
        app.world_mut().resource_mut::<ActiveSky>().0 = Some(SkyEnvironment {
            clouds: SkyClouds::Legacy(false),
            ..CLOUDY
        });
        preview(&mut app, Some(bundled.clone())).expect("bundled WGSL compiles live");
        assert_eq!(
            clear,
            capture(&mut app),
            "live and bundled shader layouts match"
        );
        let color = bundled.replace(
            "return vec4(base * sky.tint_exposure.a * view.exposure, 1.0);",
            "var iterations = 0u;
             for (var i = 0u; i < 600u; i += 1u) { iterations += 1u; }
             let reached_limit = select(0.0, 1.0, iterations == 512u);
             return vec4(reached_limit, 0.0, reached_limit, 1.0);",
        );
        preview(&mut app, Some(color.clone())).expect("replacement compiles live");
        let magenta = capture(&mut app);
        assert_eq!(&magenta[..4], &[255, 0, 255, 255]);
        assert_ne!(magenta, clear);

        let syntax_error = preview(&mut app, Some("invalid wgsl".into()));
        assert!(syntax_error.unwrap_err().contains("error:"));
        let wrong_pipeline = color.replace("@binding(1)", "@binding(0)");
        let binding_error = preview(&mut app, Some(wrong_pipeline)).unwrap_err();
        assert!(binding_error.contains("binding") || binding_error.contains("Binding"));
        let wrong_entry = color.replace("fn fragment(", "fn not_fragment(");
        assert!(preview(&mut app, Some(wrong_entry))
            .unwrap_err()
            .contains("fragment"));
        assert_eq!(app.world().resource::<LiveSkyShader>().source(), color);
        assert_eq!(
            magenta,
            capture(&mut app),
            "failure leaves the last good pipeline"
        );

        let (tx, rx) = std::sync::mpsc::channel();
        drop(rx);
        app.world().resource::<LiveSkyShader>().submit(None, tx);
        assert_eq!(
            magenta,
            capture(&mut app),
            "abandoned requests do not apply"
        );

        preview(&mut app, None).expect("reset to bundled");
        assert_eq!(app.world().resource::<LiveSkyShader>().source(), bundled);
        assert_eq!(
            clear,
            capture(&mut app),
            "reset renders the bundled shader again"
        );

        app.world_mut().resource_mut::<ActiveSky>().0 = None;
        *app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::IDENTITY.looking_to(sun_direction(), Vec3::Y);
        let default_sky = capture(&mut app);
        let pixel = |x, y| {
            let offset = ((y * IMAGE_SIZE + x) * 4) as usize;
            &default_sky[offset..offset + 4]
        };
        let blue_sky = pixel(12, IMAGE_SIZE / 2);
        assert!(blue_sky[0] > blue_sky[1] && blue_sky[1] > blue_sky[2]);
        let sun_disk = pixel(IMAGE_SIZE / 2, IMAGE_SIZE / 2);
        assert!(sun_disk[2] > blue_sky[2] && sun_disk[2] > 240);
    }
}
