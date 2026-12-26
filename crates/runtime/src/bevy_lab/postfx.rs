//! Camera-local versions of Bevy's 3D lighting and post-processing examples.
mod controls;
mod grading;
mod motion;
mod exposure;
mod volume;
mod oit;
mod glow;

use bevy::{
    camera::{Hdr, ScalingMode},
    core_pipeline::{
        oit::OrderIndependentTransparencySettings,
        prepass::{DeferredPrepass, DepthPrepass, MotionVectorPrepass, NormalPrepass},
    },
    ecs::{lifecycle::HookContext, world::DeferredWorld},
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    light::{
        atmosphere::ScatteringMedium, AmbientLight, Atmosphere, FogVolume, NotShadowCaster,
        NotShadowReceiver, VolumetricFog, VolumetricLight,
    },
    material::OpaqueRendererMethod,
    pbr::{
        AtmosphereSettings, ContactShadows, ScreenSpaceAmbientOcclusion, ScreenSpaceReflections,
        ScreenSpaceTransmission,
    },
    post_process::{
        auto_exposure::{AutoExposure, AutoExposurePlugin},
        motion_blur::MotionBlur,
    },
    prelude::*,
    render::{
        occlusion_culling::OcclusionCulling,
        render_resource::{Extent3d, TextureDimension, TextureFormat},
        view::ColorGrading,
        RenderApp,
    },
};

pub(super) fn plugin(app: &mut App) {
    if app.get_sub_app(RenderApp).is_some() && !app.is_plugin_added::<AutoExposurePlugin>() {
        app.add_plugins(AutoExposurePlugin);
    }
    app.add_systems(Update, (animate, controls::input, controls::orbit, motion::drive));
    app.add_systems(Update, (exposure::input, volume::input, oit::input));
    app.add_systems(Update, glow::update);
}

// Unwind only what this root changed, including Bevy's required prepasses.
type Restore = Box<dyn FnOnce(&mut World) + Send + Sync>;

#[derive(Component, Default)]
#[component(on_remove = restore)]
struct CameraChanges(Vec<Restore>);

impl CameraChanges {
    fn set<T: Component + Clone>(&mut self, world: &mut World, camera: Entity, value: T) {
        self.remember::<T>(world, camera);
        world.entity_mut(camera).insert(value);
    }

    fn remember<T: Component + Clone>(&mut self, world: &World, camera: Entity) {
        let old = world.get::<T>(camera).cloned();
        self.0.push(Box::new(move |world| {
            if let Ok(mut camera) = world.get_entity_mut(camera) {
                if let Some(value) = old {
                    camera.insert(value);
                } else {
                    camera.remove::<T>();
                }
            }
        }));
    }
}

fn restore(mut world: DeferredWorld, context: HookContext) {
    if let Some(mut changes) = world.get_mut::<CameraChanges>(context.entity) {
        let undo = std::mem::take(&mut changes.0);
        world.commands().queue(move |world: &mut World| {
            for restore in undo.into_iter().rev() {
                restore(world);
            }
        });
    }
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if !matches!(
        id,
        "atmospheric_fog" | "atmosphere" | "fog" | "auto_exposure" | "contact_shadows"
            | "ssao" | "deferred_rendering" | "motion_blur" | "order_independent_transparency"
            | "orthographic" | "shadow_caster_receiver" | "transmission" | "color_grading"
            | "volumetric_fog" | "fog_volumes" | "scrolling_fog" | "pcss"
            | "occlusion_culling" | "ssr" | "bloom_3d"
    ) {
        return false;
    }
    let id = id.to_owned();
    commands.queue(move |world: &mut World| {
        let Some(target) = world.get::<UiTargetCamera>(root) else {
            return;
        };
        let camera = target.entity();
        if world.get::<Camera3d>(camera).is_none() {
            return;
        }
        setup(world, root, camera, &id);
        if matches!(id.as_str(), "atmospheric_fog" | "fog" | "atmosphere" | "contact_shadows"
            | "ssao" | "motion_blur" | "shadow_caster_receiver" | "color_grading" | "ssr")
        {
            world.entity_mut(root).insert(controls::Panel { camera, id });
        }
    });
    true
}

fn setup(world: &mut World, root: Entity, camera: Entity, id: &str) {
    let mut changes = CameraChanges::default();
    macro_rules! set {
        ($($value:expr),+ $(,)?) => {
            $(changes.set(world, camera, $value);)+
        };
    }
    match id {
        "bloom_3d" => glow::setup(world, root, camera, &mut changes),
        "fog" | "atmospheric_fog" => {
            let falloff = if id == "fog" {
                FogFalloff::Linear { start: 5., end: 22. }
            } else {
                FogFalloff::from_visibility_colors(
                    24.,
                    Color::srgb(0.35, 0.5, 0.66),
                    Color::srgb(0.8, 0.844, 1.),
                )
            };
            set!(DistanceFog {
                color: Color::srgb(0.46, 0.63, 0.83),
                directional_light_color: Color::srgba(1., 0.9, 0.73, 0.5),
                directional_light_exponent: 24.,
                falloff,
            });
        }
        "atmosphere" => {
            changes.remember::<bevy::camera::Exposure>(world, camera);
            if let Some(mut media) = world.get_resource_mut::<Assets<ScatteringMedium>>() {
                let medium = media.add(ScatteringMedium::default());
                world.spawn((ChildOf(root), Atmosphere::earth(medium)));
                set!(Hdr, AtmosphereSettings::default());
                sun(world, root, id);
            }
        }
        "auto_exposure" => {
            changes.remember::<Transform>(world, camera);
            let exposure = exposure::setup(world, root, camera);
            set!(Hdr, exposure);
            world.spawn((
                ChildOf(root),
                Transform::from_xyz(0., 2.5, 1.),
                PointLight::default(),
                Pulsing,
            ));
        }
        "contact_shadows" => {
            set!(Msaa::Off, DepthPrepass, contact_shadows());
            sun(world, root, id);
        }
        "ssao" => {
            changes.remember::<bevy::render::camera::TemporalJitter>(world, camera);
            set!(
                Hdr,
                Msaa::Off,
                DepthPrepass,
                NormalPrepass,
                AmbientLight {
                    brightness: 1000.,
                    ..default()
                },
                ScreenSpaceAmbientOcclusion::default(),
            );
        }
        "deferred_rendering" | "ssr" => {
            set!(Hdr, Msaa::Off, DepthPrepass, DeferredPrepass);
            if id == "ssr" {
                set!(ScreenSpaceReflections::default());
                changes.remember::<Transform>(world, camera);
            }
            special_meshes(world, root, id);
        }
        "motion_blur" => {
            changes.remember::<Transform>(world, camera);
            motion::setup(world, root, camera);
            set!(Hdr, Msaa::Off, DepthPrepass, MotionVectorPrepass, MotionBlur {
                shutter_angle: 1.,
                samples: 12,
            });
        }
        "order_independent_transparency" => {
            changes.remember::<Transform>(world, camera);
            changes.remember::<DepthPrepass>(world, camera);
            set!(Hdr, Msaa::Off, OrderIndependentTransparencySettings::default());
            sun(world, root, id);
            oit::setup(world, root, camera);
        }
        "orthographic" => {
            set!(Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::FixedVertical { viewport_height: 7. },
                ..OrthographicProjection::default_3d()
            }));
        }
        "shadow_caster_receiver" => {
            sun(world, root, id);
            world.spawn((
                ChildOf(root),
                PointLight { intensity: 0., shadow_maps_enabled: true, ..default() },
                Transform::from_xyz(4., 5., 0.),
            ));
            special_meshes(world, root, id);
        }
        "transmission" => {
            set!(Hdr, Msaa::Off, ScreenSpaceTransmission { steps: 3, ..default() });
            special_meshes(world, root, id);
        }
        "color_grading" => {
            let mut grading = ColorGrading::default();
            grading.global.temperature = 0.18;
            grading.global.post_saturation = 1.5;
            grading.shadows.contrast = 1.18;
            set!(Hdr, grading);
        }
        "volumetric_fog" | "fog_volumes" | "scrolling_fog" => {
            set!(Hdr, Msaa::Off, DepthPrepass, VolumetricFog::default());
            sun(world, root, id);
            fog_volumes(world, root, id);
            if id == "volumetric_fog" {
                volume::setup(world, root);
            }
        }
        "pcss" => sun(world, root, id),
        "occlusion_culling" => {
            set!(DepthPrepass, OcclusionCulling);
        }
        _ => return,
    }
    world.entity_mut(root).insert(changes);
}

fn contact_shadows() -> ContactShadows {
    ContactShadows { length: 1.2, ..default() }
}

fn sun(world: &mut World, root: Entity, id: &str) {
    let mut sun = world.spawn((
        ChildOf(root),
        Transform::from_xyz(-4., 5., -2.).looking_at(Vec3::ZERO, Vec3::Y),
        DirectionalLight {
            illuminance: 12_000.,
            shadow_maps_enabled: id != "contact_shadows",
            contact_shadows_enabled: id == "contact_shadows",
            soft_shadow_size: (id == "pcss").then_some(0.16),
            ..default()
        },
    ));
    if matches!(id, "volumetric_fog" | "fog_volumes" | "scrolling_fog") {
        sun.insert(VolumetricLight);
    }
    if id == "atmosphere" {
        sun.insert(controls::Orbit::default());
    }
}

// Only materials and shadow flags not expressible by BevyMesh live here.
fn special_meshes(world: &mut World, root: Entity, id: &str) {
    if !world.contains_resource::<Assets<Mesh>>() || !world.contains_resource::<Assets<StandardMaterial>>() {
        return;
    }
    let sphere = world.resource_mut::<Assets<Mesh>>().add(Sphere::new(0.88));
    let mut add = |mesh, translation, material| {
        let handle = world.resource_mut::<Assets<StandardMaterial>>().add(material);
        world.spawn((ChildOf(root), Mesh3d(mesh), MeshMaterial3d(handle),
            Transform::from_translation(translation))).id()
    };
    match id {
        "transmission" => {
            add(sphere, Vec3::new(0., 0., 1.), StandardMaterial {
                specular_transmission: 1.,
                thickness: 1.4,
                ior: 1.5,
                perceptual_roughness: 0.06,
                ..default()
            });
        }
        "shadow_caster_receiver" => {
            let material = StandardMaterial::from(Color::srgb(0.9, 0.45, 0.1));
            let left = add(sphere.clone(), Vec3::new(-1.3, 0., 0.), material.clone());
            let right = add(sphere, Vec3::new(1.3, 0., 0.), material);
            world.entity_mut(left).insert(NotShadowCaster);
            world.entity_mut(right).insert(NotShadowReceiver);
            // Keep the receiver under the lab root too, so R visibly affects the ground.
            let floor = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(24., 0.1, 24.));
            let material = world.resource_mut::<Assets<StandardMaterial>>()
                .add(Color::srgb(0.58, 0.64, 0.72));
            world.spawn((ChildOf(root), Mesh3d(floor), MeshMaterial3d(material),
                Transform::from_xyz(0., -1.05, -4.)));
        }
        _ => {
            // Opt individual materials into the G-buffer, never change the global renderer.
            for (x, color) in [(-1.2, Color::srgb(0.92, 0.25, 0.08)), (1.2, Color::srgb(0.1, 0.64, 0.9))] {
                add(sphere.clone(), Vec3::new(x, -0.12, 0.), StandardMaterial {
                    base_color: color,
                    opaque_render_method: OpaqueRendererMethod::Deferred,
                    ..default()
                });
            }
            if id == "ssr" {
                let floor = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(16., 0.1, 16.));
                let mirror = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                    metallic: 0.92,
                    perceptual_roughness: 0.08,
                    opaque_render_method: OpaqueRendererMethod::Deferred,
                    ..default()
                });
                world.spawn((ChildOf(root), Mesh3d(floor), MeshMaterial3d(mirror), Transform::from_xyz(0., -1.05, 0.)));
            }
        }
    }
}

fn fog_volumes(world: &mut World, root: Entity, id: &str) {
    if id == "fog_volumes" {
        for (x, fog_color) in [(-2., Color::srgb(0.2, 0.5, 1.)), (2., Color::srgb(1., 0.42, 0.2))] {
            world.spawn((
                ChildOf(root),
                Transform::from_xyz(x, 0., 0.).with_scale(Vec3::new(3.5, 3., 6.)),
                FogVolume { fog_color, density_factor: 0.25, ..default() },
            ));
        }
        return;
    }
    let mut fog = FogVolume::default();
    if id == "scrolling_fog" {
        let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
            return;
        };
        // A small, tileable 3D density field, independent of example asset packs.
        let data = (0..32 * 32 * 32).map(|i| {
            let p = Vec3::new((i % 32) as f32, (i / 32 % 32) as f32, (i / 1024) as f32)
                * (std::f32::consts::TAU / 32.);
            let wave = (p.x * 2. + p.z.sin()).sin() + (p.y + p.x.cos()).cos() + p.z.sin();
            (85. + 85. * wave) as u8
        }).collect();
        let mut image = Image::new(
            Extent3d { width: 32, height: 32, depth_or_array_layers: 32 },
            TextureDimension::D3, data, TextureFormat::R8Unorm, default(),
        );
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            address_mode_w: ImageAddressMode::Repeat,
            ..ImageSamplerDescriptor::linear()
        });
        fog.density_texture = Some(images.add(image));
        fog.density_factor = 0.45;
    }
    let mut volume = world.spawn((ChildOf(root), Transform::from_scale(Vec3::new(14., 5., 14.)), fog));
    if id == "scrolling_fog" {
        volume.insert(Drifting);
    }
}

#[derive(Component)]
struct Drifting;
#[derive(Component)]
struct Pulsing;

fn animate(
    time: Option<Res<Time>>,
    mut fog: Query<&mut FogVolume, With<Drifting>>,
    mut lights: Query<&mut PointLight, With<Pulsing>>,
) {
    let Some(time) = time else { return };
    for mut volume in &mut fog {
        volume.density_texture_offset.x = (time.elapsed_secs() * 0.09).fract();
    }
    for mut light in &mut lights {
        light.intensity = 10f32.powf(5. + 2. * time.elapsed_secs().sin());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_effects_release_the_host_camera_and_obey_the_input_gate() {
        use crate::bevy_controls::ControlsBlocked;
        use bevy::render::camera::TemporalJitter;
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(ControlsBlocked(true));
        plugin(&mut app);
        let target = app.world_mut().spawn(Camera3d::default()).id();
        let other = app.world_mut().spawn(Camera3d::default()).id();
        for id in ["ssao", "contact_shadows", "motion_blur", "atmospheric_fog"] {
            let world = app.world_mut();
            let root = world.spawn(UiTargetCamera(target)).id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(KeyCode::Space);
            world.resource_mut::<ControlsBlocked>().0 = true;
            app.update();
            assert!(app.world().get::<TemporalJitter>(target).is_none());
            if id == "motion_blur" {
                assert!(!app.world().get::<motion::Rig>(root).unwrap().chase);
            }
            app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
            app.update();
            let world = app.world_mut();
            match id {
                "ssao" => assert!(world.get::<TemporalJitter>(target).is_some()),
                "contact_shadows" => assert!(world.get::<ContactShadows>(target).is_none()),
                "motion_blur" => {
                    assert!(world.get::<motion::Rig>(root).unwrap().chase);
                    assert_eq!(world.get::<MotionBlur>(target).unwrap().shutter_angle, 1.);
                    assert_eq!(world.get::<Transform>(target).unwrap().translation, Vec3::new(2., 2., 5.));
                }
                _ => assert_eq!(world.get::<DistanceFog>(target).unwrap().color.alpha(), 0.),
            }
            assert!(world.get::<TemporalJitter>(other).is_none());
            world.despawn(root);
            world.flush();
            assert!(world.get::<TemporalJitter>(target).is_none());
            assert!(world.get::<DistanceFog>(target).is_none());
            assert!(world.get::<MotionBlur>(target).is_none());
            assert_eq!(world.get::<Transform>(target).unwrap().translation, Vec3::ZERO);
        }
    }

    #[test]
    fn restores_only_the_target_camera_when_the_lab_closes() {
        let mut world = World::new();
        let target = world.spawn((Camera3d::default(), Msaa::Sample4, DepthPrepass)).id();
        let other = world.spawn(Camera3d::default()).id();
        let root = world.spawn(UiTargetCamera(target)).id();
        assert!(spawn("ssao", root, &mut world.commands()));
        world.flush();
        assert_eq!(world.get::<Msaa>(target), Some(&Msaa::Off));
        assert!(world.get::<ScreenSpaceAmbientOcclusion>(target).is_some());
        assert!(world.get::<ScreenSpaceAmbientOcclusion>(other).is_none());
        world.despawn(root);
        world.flush();
        assert_eq!(world.get::<Msaa>(target), Some(&Msaa::Sample4));
        assert!(world.get::<DepthPrepass>(target).is_some());
        assert!(world.get::<NormalPrepass>(target).is_none());
        assert!(world.get::<AmbientLight>(target).is_none());
        assert!(world.get::<ScreenSpaceAmbientOcclusion>(target).is_none());
    }
}
