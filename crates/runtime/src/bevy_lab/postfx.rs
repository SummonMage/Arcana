//! Camera-local versions of Bevy's 3D lighting and post-processing examples.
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
    app.add_systems(Update, animate);
}

// Unwind only what this root changed, including Bevy's required prepasses.
type Restore = Box<dyn FnOnce(&mut World) + Send + Sync>;

#[derive(Component, Default)]
#[component(on_remove = restore)]
struct CameraChanges(Vec<Restore>);

impl CameraChanges {
    fn set<T: Component + Clone>(&mut self, world: &mut World, camera: Entity, value: T) {
        let old = world.get::<T>(camera).cloned();
        world.entity_mut(camera).insert(value);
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
            | "occlusion_culling" | "ssr"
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
            if let Some(mut media) = world.get_resource_mut::<Assets<ScatteringMedium>>() {
                let medium = media.add(ScatteringMedium::default());
                world.spawn((ChildOf(root), Atmosphere::earth(medium)));
                set!(Hdr, AtmosphereSettings::default());
                sun(world, root, id);
            }
        }
        "auto_exposure" => {
            set!(Hdr, AutoExposure::default());
            world.spawn((
                ChildOf(root),
                Transform::from_xyz(0., 2.5, 1.),
                PointLight::default(),
                Pulsing,
            ));
        }
        "contact_shadows" => {
            set!(Msaa::Off, DepthPrepass, ContactShadows {
                length: 1.2,
                ..default()
            });
            sun(world, root, id);
        }
        "ssao" => {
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
            }
            special_meshes(world, root, id);
        }
        "motion_blur" => {
            set!(Hdr, Msaa::Off, DepthPrepass, MotionVectorPrepass, MotionBlur {
                shutter_angle: 1.,
                samples: 12,
            });
        }
        "order_independent_transparency" => {
            set!(Msaa::Off, OrderIndependentTransparencySettings::default());
        }
        "orthographic" => {
            set!(Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::FixedVertical { viewport_height: 7. },
                ..OrthographicProjection::default_3d()
            }));
        }
        "shadow_caster_receiver" => {
            sun(world, root, id);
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
        }
        "pcss" => sun(world, root, id),
        "occlusion_culling" => {
            set!(DepthPrepass, OcclusionCulling);
        }
        _ => return,
    }
    world.entity_mut(root).insert(changes);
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
