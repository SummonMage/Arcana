//! Headless probes of the 3D examples' controls and Bevy's render inputs, not pixel tests.

use bevy::{
    camera::{
        visibility::{CubemapVisibleEntities, InheritedVisibility, VisibleEntities},
        Exposure, PhysicalCameraParameters,
    },
    ecs::schedule::ScheduleLabel,
    extract::{extract_component::ExtractComponent, ExtractPlugin, MainEntity},
    light::{
        check_point_light_mesh_visibility, cluster::ClusterVisibilityClass, update_point_light_frusta,
        FogVolume, NotShadowCaster, NotShadowReceiver, ShadowFilteringMethod, VolumetricFog,
        VolumetricLight,
    },
    pbr::{
        extract_meshes_for_cpu_building, DistanceFog, FogFalloff, MeshFlags,
        RenderMaterialInstances, RenderMeshInstances,
    },
    prelude::*,
    render::{
        material_bind_groups::RenderMaterialBindings, view::RenderVisibilityRanges,
        ExtractSchedule, Render, RenderApp, RenderSystems,
    },
};
use std::{any::TypeId, time::Duration};

fn scene() -> App {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<Time>();
    app
}

// Releasing and pressing again is a new edge. Extra app.update() calls simulate holding.
fn frame(app: &mut App, secs: f32, keys: &[KeyCode]) {
    let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    input.reset_all();
    for &key in keys {
        input.press(key);
    }
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(secs));
    app.update();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
}

fn close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 1e-5, "{actual} != {expected}");
}

#[test]
fn fog() {
    let mut app = scene();
    let camera = app.world_mut().spawn((
        Camera3d::default(),
        DistanceFog {
            color: Color::WHITE,
            falloff: FogFalloff::Linear { start: 5., end: 20. },
            ..default()
        },
    )).id();
    app.add_systems(Update, |mut fog: Single<&mut DistanceFog>, time: Res<Time>, keys: Res<ButtonInput<KeyCode>>| {
        if keys.just_pressed(KeyCode::Digit2) {
            fog.falloff = FogFalloff::from_visibility(15.);
        } else if keys.just_pressed(KeyCode::Digit3) {
            fog.falloff = FogFalloff::from_visibility_squared(15.);
        }
        if keys.pressed(KeyCode::KeyQ) {
            match &mut fog.falloff {
                FogFalloff::Linear { start, .. } => *start -= time.delta_secs() * 3.,
                FogFalloff::Exponential { density } | FogFalloff::ExponentialSquared { density } => {
                    *density = (*density - time.delta_secs() * 0.1).max(0.);
                }
                _ => {}
            }
        }
    });
    let extracted = |app: &App| {
        DistanceFog::extract_component(app.world().get::<DistanceFog>(camera).unwrap())
            .unwrap().falloff
    };
    frame(&mut app, 0.5, &[KeyCode::KeyQ]);
    app.update();
    assert!(matches!(extracted(&app), FogFalloff::Linear { start: 2., end: 20. }));
    frame(&mut app, 0., &[KeyCode::Digit2]);
    let FogFalloff::Exponential { density } = extracted(&app) else { panic!() };
    close((-density * 15.).exp(), 0.05);
    frame(&mut app, 0., &[KeyCode::Digit3]);
    let FogFalloff::ExponentialSquared { density } = extracted(&app) else { panic!() };
    close((-(density * 15.).powi(2)).exp(), 0.05);
    frame(&mut app, 2., &[KeyCode::KeyQ]);
    assert!(matches!(extracted(&app), FogFalloff::ExponentialSquared { density: 0. }));
}

#[test]
fn atmospheric_fog() {
    let mut app = scene();
    let camera = app.world_mut().spawn((
        Camera3d::default(),
        DistanceFog {
            color: Color::srgba(0.35, 0.48, 0.66, 1.),
            directional_light_color: Color::srgba(1., 0.95, 0.85, 0.5),
            directional_light_exponent: 30.,
            falloff: FogFalloff::from_visibility_colors(
                15., Color::srgb(0.35, 0.5, 0.66), Color::srgb(0.8, 0.844, 1.),
            ),
        },
    )).id();
    app.add_systems(Update, |mut fog: Single<&mut DistanceFog>, keys: Res<ButtonInput<KeyCode>>| {
        if keys.just_pressed(KeyCode::Space) {
            let alpha = fog.color.alpha();
            fog.color.set_alpha(1. - alpha);
        }
        if keys.just_pressed(KeyCode::KeyS) {
            let alpha = fog.directional_light_color.alpha();
            fog.directional_light_color.set_alpha(0.5 - alpha);
        }
    });
    for (keys, alpha, sun) in [
        (vec![KeyCode::Space], 0., 0.5),
        (vec![KeyCode::KeyS], 0., 0.),
        (vec![KeyCode::Space, KeyCode::KeyS], 1., 0.5),
    ] {
        frame(&mut app, 0., &keys);
        app.update();
        let fog = DistanceFog::extract_component(app.world().get::<DistanceFog>(camera).unwrap()).unwrap();
        assert_eq!((fog.color.alpha(), fog.directional_light_color.alpha()), (alpha, sun));
        let FogFalloff::Atmospheric { extinction, inscattering } = fog.falloff else { panic!() };
        assert!(extinction.x > extinction.y && extinction.y > extinction.z);
        assert!(inscattering.x < inscattering.y && inscattering.y < inscattering.z);
        close((-inscattering.z * 15.).exp(), 0.05);
    }
}

#[test]
fn scrolling_fog() {
    let mut app = scene();
    app.add_systems(Update, |time: Res<Time>, mut volumes: Query<&mut FogVolume>| {
        for mut volume in &mut volumes {
            volume.density_texture_offset.z += 0.04 * time.delta_secs();
        }
    });
    let volume = app.world_mut().spawn(FogVolume {
        density_texture: Some(Handle::default()),
        density_texture_offset: Vec3::new(0.2, 0.3, 0.99),
        ..default()
    }).id();
    frame(&mut app, 0.25, &[]);
    frame(&mut app, 0.5, &[]);
    let fog = app.world().get::<FogVolume>(volume).unwrap();
    // The sampler repeats; the system doesn't clamp the offset at the texture edge.
    assert!(fog.density_texture_offset.abs_diff_eq(Vec3::new(0.2, 0.3, 1.02), 1e-6));
    assert!(fog.density_texture.is_some());
}

#[test]
fn volumetric_fog() {
    let mut app = scene();
    app.world_mut().spawn((Camera3d::default(), VolumetricFog::default()));
    let point = app.world_mut().spawn((PointLight { shadow_maps_enabled: true, ..default() }, VolumetricLight)).id();
    let spot = app.world_mut().spawn((SpotLight { shadow_maps_enabled: true, ..default() }, VolumetricLight)).id();
    let sun = app.world_mut().spawn((DirectionalLight::default(), VolumetricLight)).id();
    app.add_systems(Update, |keys: Res<ButtonInput<KeyCode>>, mut commands: Commands,
        lights: Query<(Entity, Has<PointLight>, Has<SpotLight>, Has<VolumetricLight>)>| {
        for (entity, point, spot, enabled) in &lights {
            if (point && keys.just_pressed(KeyCode::KeyP)) || (spot && keys.just_pressed(KeyCode::KeyL)) {
                if enabled {
                    commands.entity(entity).remove::<VolumetricLight>();
                } else {
                    commands.entity(entity).insert(VolumetricLight);
                }
            }
        }
    });
    for (key, expected) in [
        (KeyCode::KeyP, [false, true, true]),
        (KeyCode::KeyL, [false, false, true]),
        (KeyCode::KeyP, [true, false, true]),
    ] {
        frame(&mut app, 0., &[key]);
        app.update();
        assert_eq!([point, spot, sun].map(|e| app.world().entity(e).contains::<VolumetricLight>()), expected);
        assert!(app.world().get::<PointLight>(point).unwrap().shadow_maps_enabled);
        assert!(app.world().get::<SpotLight>(spot).unwrap().shadow_maps_enabled);
    }
}

#[test]
fn lighting() {
    let mut app = scene();
    let parameters = PhysicalCameraParameters::default();
    let camera = app.world_mut().spawn((Camera3d::default(), Exposure::from_physical_camera(parameters))).id();
    app.insert_resource(GlobalAmbientLight { brightness: 200., ..default() });
    app.add_systems(Update, |keys: Res<ButtonInput<KeyCode>>, mut p: Local<PhysicalCameraParameters>,
        mut exposure: Single<&mut Exposure>, mut ambient: ResMut<GlobalAmbientLight>| {
        if keys.just_pressed(KeyCode::Digit2) {
            p.aperture_f_stops *= 2.;
        }
        if keys.just_pressed(KeyCode::Digit4) {
            p.shutter_speed_s *= 2.;
        }
        if keys.just_pressed(KeyCode::Digit6) {
            p.sensitivity_iso += 100.;
        }
        if keys.just_pressed(KeyCode::KeyR) {
            *p = default();
        }
        if keys.just_pressed(KeyCode::Space) {
            ambient.brightness = if ambient.brightness > 0. { 0. } else { 200. };
        }
        **exposure = Exposure::from_physical_camera(*p);
    });
    let exposure = |app: &App| app.world().get::<Exposure>(camera).unwrap().exposure();
    let base = exposure(&app);
    assert!(base > 0.);
    frame(&mut app, 0., &[KeyCode::Digit2, KeyCode::Space]);
    app.update();
    close(exposure(&app) / base, 0.25);
    assert_eq!(app.world().resource::<GlobalAmbientLight>().brightness, 0.);
    frame(&mut app, 0., &[KeyCode::Digit4]);
    close(exposure(&app) / base, 0.5);
    frame(&mut app, 0., &[KeyCode::Digit6]);
    close(exposure(&app) / base, 0.5 * (1. + 100. / parameters.sensitivity_iso));
    frame(&mut app, 0., &[KeyCode::KeyR, KeyCode::Space]);
    close(exposure(&app) / base, 1.);
    assert_eq!(app.world().resource::<GlobalAmbientLight>().brightness, 200.);
}

#[test]
fn shadow_caster_receiver() {
    let mut app = scene();
    // Run Bevy's CPU mesh extraction so we check the actual receiver bit without a GPU.
    app.add_plugins((
        TaskPoolPlugin::default(),
        ExtractPlugin::<RenderApp>::new(
            |_, _| {},
            Render::base_schedule,
            Render.intern(),
            RenderSystems::ExtractCommands.intern(),
            RenderSystems::PostCleanup.intern(),
        ),
    ));
    app.sub_app_mut(RenderApp)
        .insert_resource(RenderMeshInstances::CpuBuilding(default()))
        .init_resource::<RenderMaterialInstances>()
        .init_resource::<RenderMaterialBindings>()
        .init_resource::<RenderVisibilityRanges>()
        .add_systems(ExtractSchedule, extract_meshes_for_cpu_building);
    let mesh = || (Mesh3d::default(), InheritedVisibility::VISIBLE, ViewVisibility::VISIBLE);
    let plane = app.world_mut().spawn((mesh(), NotShadowCaster, NotShadowReceiver)).id();
    let ground = app.world_mut().spawn(mesh()).id();
    let point = app.world_mut().spawn((
        PointLight { intensity: 0., shadow_maps_enabled: true, ..default() },
        ViewVisibility::VISIBLE,
    )).id();
    let sun = app.world_mut().spawn(DirectionalLight { shadow_maps_enabled: true, ..default() }).id();
    // Supply the camera's visible light list, then let Bevy build its shadow caster lists.
    let mut visible = VisibleEntities::default();
    visible.get_mut(TypeId::of::<ClusterVisibilityClass>()).push(point);
    app.world_mut().spawn((Camera3d::default(), visible));
    let controls = |keys: Res<ButtonInput<KeyCode>>, mut commands: Commands,
        meshes: Query<(Entity, Has<NotShadowCaster>, Has<NotShadowReceiver>), With<Mesh3d>>,
        mut point: Single<&mut PointLight>, mut sun: Single<&mut DirectionalLight>| {
        if keys.just_pressed(KeyCode::KeyL) {
            if point.intensity == 0. {
                point.intensity = 100_000_000.;
                sun.illuminance = 0.;
            } else {
                point.intensity = 0.;
                sun.illuminance = light_consts::lux::OVERCAST_DAY;
            }
        }
        for (entity, no_cast, no_receive) in &meshes {
            let mut mesh = commands.entity(entity);
            if keys.just_pressed(KeyCode::KeyC) {
                if no_cast { mesh.remove::<NotShadowCaster>(); } else { mesh.insert(NotShadowCaster); }
            }
            if keys.just_pressed(KeyCode::KeyR) {
                if no_receive { mesh.remove::<NotShadowReceiver>(); } else { mesh.insert(NotShadowReceiver); }
            }
        }
    };
    app.add_systems(Update, (controls, update_point_light_frusta, check_point_light_mesh_visibility).chain());
    let casters = |app: &App| {
        let faces = app.world().get::<CubemapVisibleEntities>(point).unwrap();
        [plane, ground].map(|e| faces.iter().any(|face| face.entities.contains(&e)))
    };
    let receivers = |app: &App| {
        let instances = app.sub_app(RenderApp).world().resource::<RenderMeshInstances>();
        let RenderMeshInstances::CpuBuilding(meshes) = instances else { panic!() };
        [plane, ground].map(|e| {
            let flags = meshes[&MainEntity::from(e)].transforms.flags;
            MeshFlags::from_bits_retain(flags).contains(MeshFlags::SHADOW_RECEIVER)
        })
    };
    frame(&mut app, 0., &[KeyCode::KeyL]);
    assert_eq!(app.world().get::<DirectionalLight>(sun).unwrap().illuminance, 0.);
    assert_eq!(casters(&app), [false, true]);
    assert_eq!(receivers(&app), [false, true]);
    frame(&mut app, 0., &[KeyCode::KeyC]);
    assert_eq!(casters(&app), [true, false]);
    assert_eq!(receivers(&app), [false, true]);
    frame(&mut app, 0., &[KeyCode::KeyR]);
    assert_eq!(casters(&app), [true, false]);
    assert_eq!(receivers(&app), [true, false]);
    frame(&mut app, 0., &[KeyCode::KeyC, KeyCode::KeyR, KeyCode::KeyL]);
    assert_eq!(app.world().get::<PointLight>(point).unwrap().intensity, 0.);
    assert!(app.world().get::<DirectionalLight>(sun).unwrap().illuminance > 0.);
    assert_eq!(receivers(&app), [false, true]);
}

#[test]
fn shadow_biases() {
    let mut app = scene();
    let camera = app.world_mut().spawn((Camera3d::default(), ShadowFilteringMethod::Hardware2x2)).id();
    let point = app.world_mut().spawn(PointLight::default()).id();
    let sun = app.world_mut().spawn(DirectionalLight::default()).id();
    app.add_systems(Update, |keys: Res<ButtonInput<KeyCode>>, mut filter: Single<&mut ShadowFilteringMethod>,
        mut point: Single<&mut PointLight>, mut sun: Single<&mut DirectionalLight>| {
        if keys.just_pressed(KeyCode::KeyF) {
            **filter = match **filter {
                ShadowFilteringMethod::Hardware2x2 => ShadowFilteringMethod::Gaussian,
                ShadowFilteringMethod::Gaussian => ShadowFilteringMethod::Temporal,
                ShadowFilteringMethod::Temporal => ShadowFilteringMethod::Hardware2x2,
            };
        }
        if keys.just_pressed(KeyCode::Digit2) { point.shadow_depth_bias += 0.005; }
        if keys.just_pressed(KeyCode::Digit8) { sun.shadow_normal_bias += 0.1; }
        if keys.just_pressed(KeyCode::KeyZ) {
            point.shadow_depth_bias = 0.;
            sun.shadow_normal_bias = 0.;
        }
        if keys.just_pressed(KeyCode::KeyR) {
            point.shadow_depth_bias = PointLight::DEFAULT_SHADOW_DEPTH_BIAS;
            sun.shadow_normal_bias = DirectionalLight::DEFAULT_SHADOW_NORMAL_BIAS;
        }
    });
    let biases = |app: &App| (app.world().get::<PointLight>(point).unwrap().shadow_depth_bias,
        app.world().get::<DirectionalLight>(sun).unwrap().shadow_normal_bias);
    let initial = biases(&app);
    frame(&mut app, 0., &[KeyCode::KeyZ, KeyCode::KeyF]);
    assert_eq!(biases(&app), (0., 0.));
    assert_eq!(*app.world().get::<ShadowFilteringMethod>(camera).unwrap(), ShadowFilteringMethod::Gaussian);
    frame(&mut app, 0., &[KeyCode::Digit2, KeyCode::Digit8, KeyCode::KeyF]);
    app.update();
    assert_eq!(biases(&app), (0.005, 0.1));
    assert_eq!(*app.world().get::<ShadowFilteringMethod>(camera).unwrap(), ShadowFilteringMethod::Temporal);
    frame(&mut app, 0., &[KeyCode::KeyR, KeyCode::KeyF]);
    assert_eq!(biases(&app), initial);
    assert_eq!(*app.world().get::<ShadowFilteringMethod>(camera).unwrap(), ShadowFilteringMethod::Hardware2x2);
}
