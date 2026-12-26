//! Headless render-world checks for Bevy's examples/3d.

use bevy::{
    camera::{Exposure, RenderTarget, RenderTargetInfo},
    core_pipeline::{
        core_3d::extract_camera_prepass_phase,
        deferred::{AlphaMask3dDeferred, Opaque3dDeferred},
        prepass::{
            AlphaMask3dPrepass, DepthPrepass, MotionVectorPrepass, NormalPrepass, Opaque3dPrepass,
        },
        skybox::{SkyboxUniforms, extract_skybox},
    },
    curve::cubic_splines::LinearSpline,
    ecs::schedule::{ScheduleLabel, SystemSet},
    extract::extract_plugin::ExtractPlugin,
    light::{Atmosphere, Skybox},
    pbr::{
        AtmosphereSettings, ContactShadows, ExtractedAtmosphere, GpuAtmosphereSettings,
        ParallaxMappingMethod, ScreenSpaceAmbientOcclusion, StandardMaterialFlags,
        StandardMaterialKey, StandardMaterialUniform, extract_atmosphere,
    },
    post_process::{
        auto_exposure::{AutoExposure, AutoExposureCompensationCurve},
        motion_blur::{MotionBlur, MotionBlurUniform},
    },
    prelude::*,
    render::{
        ExtractSchedule, Render, RenderApp, RenderSystems,
        batching::gpu_preprocessing::{GpuPreprocessingMode, GpuPreprocessingSupport},
        camera::{CameraMainPassTextureFormats, CameraRenderGraph, ExtractedCamera, SortedCameras, extract_cameras, sort_cameras},
        extract_component::ExtractComponentPlugin,
        render_asset::RenderAssets,
        render_phase::ViewBinnedRenderPhases,
        render_resource::{AsBindGroupShaderType, encase::UniformBuffer},
        sync_world::{RenderEntity, SyncToRenderWorld},
        texture::{GpuImage, ManualTextureViews},
        view::{ColorGrading, ExtractedView},
    },
};

// Use Bevy's normal entity syncing and deferred extract commands without a GPU.
fn extraction_app() -> App {
    let mut app = App::new();
    app.add_plugins(ExtractPlugin::<RenderApp>::new(
        |_, _| {},
        Render::base_schedule,
        Render.intern(),
        RenderSystems::ExtractCommands.intern(),
        RenderSystems::PostCleanup.intern(),
    ));
    let render = app.sub_app_mut(RenderApp);
    render.update_schedule = Some(Render.intern());
    render.insert_resource(GpuPreprocessingSupport {
        max_supported_mode: GpuPreprocessingMode::None,
    });
    app
}

fn extracted(app: &App, entity: Entity) -> EntityRef<'_> {
    let id = app.world().get::<RenderEntity>(entity).unwrap().id();
    app.sub_app(RenderApp).world().entity(id)
}

#[test]
fn atmosphere() {
    let mut app = extraction_app();
    app.sub_app_mut(RenderApp)
        .add_systems(ExtractSchedule, extract_atmosphere);
    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            SyncToRenderWorld::default(),
            GlobalTransform::from_xyz(1., 0., 0.),
            AtmosphereSettings {
                aerial_view_lut_size: UVec3::new(16, 24, 32),
                aerial_view_lut_samples: 24,
                ..default()
            },
        ))
        .id();
    // An identity transform triggers Atmosphere's planet-surface placement
    // hook, moving its center down by one Earth radius.
    for x in [100.0, -10.0] {
        app.world_mut().spawn((
            Atmosphere::earth(Handle::default()),
            GlobalTransform::from_xyz(x, 0.0, 0.0),
        ));
    }
    app.update();
    let view = extracted(&app, camera);
    assert_eq!(
        view.get::<ExtractedAtmosphere>().unwrap().world_to_atmosphere,
        Mat4::from_translation(10.0 * Vec3::X)
    );
    let settings = view.get::<GpuAtmosphereSettings>().unwrap();
    assert_eq!(settings.aerial_view_lut_size, UVec3::new(16, 24, 32));
    assert_eq!(settings.aerial_view_lut_samples, 24);

    app.world_mut()
        .entity_mut(camera)
        .insert(GlobalTransform::from_xyz(99.0, 0.0, 0.0));
    app.update();
    assert_eq!(
        extracted(&app, camera).get::<ExtractedAtmosphere>().unwrap().world_to_atmosphere,
        Mat4::from_translation(Vec3::new(-100.0, 0.0, 0.0))
    );
    app.world_mut().entity_mut(camera).remove::<AtmosphereSettings>();
    app.update();
    let view = extracted(&app, camera);
    assert!(!view.contains::<ExtractedAtmosphere>());
    assert!(!view.contains::<GpuAtmosphereSettings>());
}

fn prepass_app() -> App {
    let mut app = extraction_app();
    app.sub_app_mut(RenderApp)
        .init_resource::<ViewBinnedRenderPhases<Opaque3dPrepass>>()
        .init_resource::<ViewBinnedRenderPhases<AlphaMask3dPrepass>>()
        .init_resource::<ViewBinnedRenderPhases<Opaque3dDeferred>>()
        .init_resource::<ViewBinnedRenderPhases<AlphaMask3dDeferred>>()
        .add_systems(ExtractSchedule, extract_camera_prepass_phase);
    app
}

#[test]
fn ssao() {
    let mut app = prepass_app();
    let camera = app.world_mut().spawn((
        Camera3d::default(),
        Msaa::Off,
        SyncToRenderWorld::default(),
    )).id();
    app.update();
    assert!(!extracted(&app, camera).contains::<NormalPrepass>());
    app.world_mut().entity_mut(camera).insert(ScreenSpaceAmbientOcclusion::default());
    app.update();
    let view = extracted(&app, camera);
    assert!(view.contains::<DepthPrepass>());
    assert!(view.contains::<NormalPrepass>());
    assert!(!view.contains::<MotionVectorPrepass>());
}

#[test]
fn contact_shadows() {
    let mut app = prepass_app();
    app.add_plugins(ExtractComponentPlugin::<ContactShadows>::default());
    let camera = app.world_mut().spawn((
        Camera3d::default(),
        ContactShadows { length: 0.8, ..default() },
    )).id();
    app.update();
    let view = extracted(&app, camera);
    assert!(view.contains::<DepthPrepass>());
    assert!(!view.contains::<NormalPrepass>());
    assert_eq!(view.get::<ContactShadows>().unwrap().length, 0.8);
    app.world_mut().entity_mut(camera).remove::<ContactShadows>();
    app.update();
    assert!(!extracted(&app, camera).contains::<ContactShadows>());
}

#[test]
fn motion_blur() {
    let mut app = prepass_app();
    app.add_plugins(ExtractComponentPlugin::<MotionBlur>::default());
    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            MotionBlur {
                shutter_angle: 0.75,
                samples: 8,
                ..default()
            },
        ))
        .id();
    app.update();
    let view = extracted(&app, camera);
    assert!(view.contains::<MotionVectorPrepass>());
    let mut buffer = UniformBuffer::new(Vec::<u8>::new());
    buffer.write(view.get::<MotionBlurUniform>().unwrap()).unwrap();
    let bytes = buffer.into_inner();
    assert_eq!(bytes[..4], 0.75_f32.to_le_bytes());
    assert_eq!(bytes[4..8], 8_u32.to_le_bytes());

    app.world_mut().entity_mut(camera).remove::<MotionBlur>();
    app.update();
    assert!(!extracted(&app, camera).contains::<MotionBlurUniform>());
}

#[test]
fn skybox() {
    let mut app = extraction_app();
    app.sub_app_mut(RenderApp).add_systems(ExtractSchedule, extract_skybox);
    let rotation = Quat::from_rotation_y(1.2);
    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            SyncToRenderWorld::default(),
            Exposure { ev100: 2.0 },
            Skybox {
                image: Some(Handle::default()),
                rotation,
                brightness: 1000.0,
            },
        ))
        .id();
    app.update();
    let view = extracted(&app, camera);
    let mut buffer = UniformBuffer::new(Vec::<u8>::new());
    buffer.write(view.get::<SkyboxUniforms>().unwrap()).unwrap();
    let bytes = buffer.into_inner();
    let brightness = f32::from_le_bytes(bytes[..4].try_into().unwrap());
    assert_eq!(brightness, 1000.0 * Exposure { ev100: 2.0 }.exposure());
    // Uniform layout aligns the inverse rotation matrix to 16 bytes.
    let transform = UniformBuffer::new(&bytes[16..]).create::<Mat4>().unwrap();
    assert!(transform.transform_vector3(rotation * Vec3::X).abs_diff_eq(Vec3::X, 1e-5));
}

#[test]
fn auto_exposure() {
    let mut app = extraction_app();
    app.add_plugins(ExtractComponentPlugin::<AutoExposure>::default());
    let mut curves = Assets::<AutoExposureCompensationCurve>::default();
    let curve = curves.add(
        AutoExposureCompensationCurve::from_curve(LinearSpline::new([
            Vec2::new(-4.0, 2.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(4.0, -2.0),
        ]))
        .unwrap(),
    );
    let mask = Assets::<Image>::default().add(Image::default());
    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            AutoExposure {
                compensation_curve: curve.clone(),
                metering_mask: mask.clone(),
                ..default()
            },
        ))
        .id();
    app.update();
    let view = extracted(&app, camera);
    let exposure = view.get::<AutoExposure>().unwrap();
    assert_eq!(exposure.compensation_curve, curve);
    assert_eq!(exposure.metering_mask, mask);
    app.world_mut().entity_mut(camera).insert(AutoExposure::default());
    app.update();
    let view = extracted(&app, camera);
    let exposure = view.get::<AutoExposure>().unwrap();
    assert_ne!(exposure.compensation_curve, curve);
    assert_ne!(exposure.metering_mask, mask);
}

#[test]
fn transmission() {
    let images = RenderAssets::<GpuImage>::default();
    let mut material = StandardMaterial {
        diffuse_transmission: 0.7,
        ..default()
    };
    let uniform: StandardMaterialUniform = material.as_bind_group_shader_type(&images);
    assert!(!material.reads_view_transmission_texture());
    assert_eq!(uniform.diffuse_transmission, 0.7);
    material.specular_transmission = 0.8;
    let uniform: StandardMaterialUniform = material.as_bind_group_shader_type(&images);
    assert!(material.reads_view_transmission_texture());
    assert_eq!(uniform.specular_transmission, 0.8);
}

#[test]
fn parallax_mapping() {
    let images = RenderAssets::<GpuImage>::default();
    let mut material = StandardMaterial {
        depth_map: Some(Handle::default()),
        parallax_depth_scale: 0.09,
        ..default()
    };
    let uniform: StandardMaterialUniform = material.as_bind_group_shader_type(&images);
    assert_eq!(uniform.parallax_depth_scale, 0.09);
    assert_eq!(uniform.max_relief_mapping_search_steps, 0);
    assert_ne!(uniform.flags & StandardMaterialFlags::DEPTH_MAP.bits(), 0);
    assert!(!StandardMaterialKey::from(&material).contains(StandardMaterialKey::RELIEF_MAPPING));

    material.parallax_mapping_method = ParallaxMappingMethod::Relief { max_steps: 24 };
    let uniform: StandardMaterialUniform = material.as_bind_group_shader_type(&images);
    assert_eq!(uniform.max_relief_mapping_search_steps, 24);
    assert!(StandardMaterialKey::from(&material).contains(StandardMaterialKey::RELIEF_MAPPING));
}

fn camera_app() -> (App, Entity, Entity) {
    let mut app = extraction_app();
    app.sub_app_mut(RenderApp)
        .init_resource::<SortedCameras>()
        .init_resource::<CameraMainPassTextureFormats>()
        .init_resource::<ManualTextureViews>()
        .init_resource::<RenderAssets<GpuImage>>()
        .add_systems(ExtractSchedule, extract_cameras)
        .add_systems(Render, sort_cameras.after(RenderSystems::ExtractCommands));
    let mut spawn = |order, clear_color| {
        let mut camera = Camera {
            order,
            clear_color,
            ..default()
        };
        camera.computed.target_info = Some(RenderTargetInfo {
            physical_size: UVec2::new(800, 600),
            ..default()
        });
        app.world_mut()
            .spawn((
                Camera3d::default(),
                camera,
                CameraRenderGraph::new(Render),
                RenderTarget::None { size: UVec2::new(800, 600) },
                SyncToRenderWorld::default(),
            ))
            .id()
    };
    let overlay = spawn(1, ClearColorConfig::None);
    let scene = spawn(0, ClearColorConfig::Default);
    (app, scene, overlay)
}

#[test]
fn color_grading() {
    let (mut app, scene, overlay) = camera_app();
    let mut grading = ColorGrading::default();
    grading.global.exposure = 1.5;
    grading.shadows.saturation = 0.2;
    grading.highlights.saturation = 0.8;
    app.world_mut().entity_mut(overlay).insert(grading);
    app.update();
    let scene_view = extracted(&app, scene);
    let overlay_view = extracted(&app, overlay);
    let grading = &overlay_view.get::<ExtractedView>().unwrap().color_grading;
    assert_eq!(grading.global.exposure, 1.5);
    assert_eq!(grading.shadows.saturation, 0.2);
    assert_eq!(grading.highlights.saturation, 0.8);
    assert_eq!(scene_view.get::<ExtractedView>().unwrap().color_grading.global.exposure, 0.0);
}

#[test]
fn two_passes() {
    let (mut app, scene, overlay) = camera_app();
    app.update();
    let cameras = app.sub_app(RenderApp).world().resource::<SortedCameras>();
    let scene_view = extracted(&app, scene);
    let overlay_view = extracted(&app, overlay);
    assert_eq!(cameras.0.len(), 2);
    assert_eq!(cameras.0[0].entity, scene_view.id());
    assert_eq!(cameras.0[1].entity, overlay_view.id());
    let pass = overlay_view.get::<ExtractedCamera>().unwrap();
    assert!(matches!(pass.clear_color, ClearColorConfig::None));
    assert_eq!(pass.sorted_camera_index_for_target, 1);
    app.world_mut().get_mut::<Camera>(overlay).unwrap().is_active = false;
    app.update();
    assert!(!extracted(&app, overlay).contains::<ExtractedView>());
    assert_eq!(app.sub_app(RenderApp).world().resource::<SortedCameras>().0.len(), 1);
}
