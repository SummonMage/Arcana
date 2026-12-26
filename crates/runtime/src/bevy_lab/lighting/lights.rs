use super::{ControlsBlocked, Motion, STAGE};
use bevy::{
    camera::{Exposure, PhysicalCameraParameters},
    color::palettes::css::*,
    light::{AmbientLight, CascadeShadowConfigBuilder},
    prelude::*,
};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_8};

#[derive(Component)]
pub(super) struct Movable;

#[derive(Component)]
pub(super) struct Settings {
    camera: PhysicalCameraParameters,
    readout: Entity,
}

fn mask(server: Option<&AssetServer>, images: &mut Assets<Image>) -> Handle<Image> {
    const LOGO: &str = "branding/bevy_logo_light.png";
    let files = bevy::asset::io::file::FileAssetReader::new("assets");
    if let Some(server) = server.filter(|_| files.root_path().join(LOGO).is_file()) {
        return server.load(LOGO);
    }
    // Keep the cutout shadow visible even without the optional example assets.
    let mut image = Image::default();
    image.resize(super::Extent3d {
        width: 16,
        height: 4,
        depth_or_array_layers: 1,
    });
    for (i, pixel) in image.data.as_mut().unwrap().chunks_exact_mut(4).enumerate() {
        let opaque = (i / 16 + i % 16 / 2) % 2 == 0;
        pixel.fill(if opaque { 255 } else { 0 });
    }
    images.add(image)
}

pub(super) fn setup(
    root: Entity,
    view: Entity,
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    server: Option<&AssetServer>,
) {
    let mut surface = |mesh: Mesh, color: Srgba, transform: Transform| {
        commands.spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color.into(),
                perceptual_roughness: 1.,
                ..default()
            })),
            transform,
            STAGE,
            ChildOf(root),
        ));
    };
    surface(
        Plane3d::default().mesh().size(10., 10.).build(),
        WHITE,
        Transform::default(),
    );
    surface(
        Cuboid::new(5., 0.15, 5.).into(),
        INDIGO,
        Transform::from_xyz(2.5, 2.5, 0.).with_rotation(Quat::from_rotation_z(FRAC_PI_2)),
    );
    surface(
        Cuboid::new(5., 0.15, 5.).into(),
        INDIGO,
        Transform::from_xyz(0., 2.5, -2.5).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
    );
    commands.spawn((
        Mesh3d(meshes.add(Rectangle::new(2., 0.5))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color_texture: Some(mask(server, images)),
            perceptual_roughness: 1.,
            alpha_mode: AlphaMode::Mask(0.5),
            cull_mode: None,
            ..default()
        })),
        Transform::from_xyz(-2.2, 0.5, 1.).with_rotation(Quat::from_rotation_y(FRAC_PI_8)),
        Movable,
        STAGE,
        ChildOf(root),
    ));
    for (mesh, color, transform) in [
        (
            meshes.add(Cuboid::default()),
            DEEP_PINK,
            Transform::from_xyz(0., 0.5, 0.),
        ),
        (
            meshes.add(Sphere::new(0.5).mesh().uv(32, 18)),
            LIMEGREEN,
            Transform::from_xyz(1.5, 1., 1.5),
        ),
    ] {
        commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(materials.add(Color::from(color))),
            transform,
            Movable,
            STAGE,
            ChildOf(root),
        ));
    }

    let bulb = meshes.add(Sphere::new(0.1).mesh().uv(32, 18));
    for (color, emissive, transform) in [
        (
            RED,
            LinearRgba::new(4., 0., 0., 0.),
            Transform::from_xyz(1., 2., 0.),
        ),
        (
            BLUE,
            LinearRgba::new(0., 0., 713., 0.),
            Transform::from_xyz(0., 4., 0.),
        ),
    ] {
        commands.spawn((
            PointLight {
                intensity: 100_000.,
                color: color.into(),
                shadow_maps_enabled: true,
                ..default()
            },
            transform,
            STAGE,
            ChildOf(root),
            children![(
                Mesh3d(bulb.clone()),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: color.into(),
                    emissive,
                    ..default()
                })),
                STAGE,
            )],
        ));
    }
    commands.spawn((
        SpotLight {
            intensity: 100_000.,
            color: LIME.into(),
            shadow_maps_enabled: true,
            inner_angle: 0.6,
            outer_angle: 0.8,
            ..default()
        },
        Transform::from_xyz(-1., 2., 0.).looking_at(Vec3::new(-1., 0., 0.), Vec3::Z),
        STAGE,
        ChildOf(root),
        children![(
            Mesh3d(meshes.add(Capsule3d::new(0.1, 0.125))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: LIME.into(),
                emissive: LinearRgba::new(0., 4., 0., 0.),
                ..default()
            })),
            Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)),
            STAGE,
        )],
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: light_consts::lux::OVERCAST_DAY,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(0., 2., 0.).with_rotation(Quat::from_rotation_x(-FRAC_PI_4)),
        CascadeShadowConfigBuilder {
            first_cascade_far_bound: 4.,
            maximum_distance: 10.,
            ..default()
        }
        .build(),
        Motion::Sun,
        STAGE,
        ChildOf(root),
    ));

    let readout = commands
        .spawn((
            Text::default(),
            Node {
                position_type: PositionType::Absolute,
                bottom: px(12),
                left: px(12),
                padding: UiRect::all(px(6)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    let camera = PhysicalCameraParameters::default();
    commands.entity(view).insert((
        Transform::from_xyz(-2., 2.5, 5.).looking_at(Vec3::ZERO, Vec3::Y),
        AmbientLight {
            color: ORANGE_RED.into(),
            brightness: 200.,
            ..default()
        },
        Exposure::from_physical_camera(camera),
        Settings { camera, readout },
    ));
}

pub(super) fn update(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    time: Option<Res<Time>>,
    mut views: Query<(&mut Settings, &mut Exposure, &mut AmbientLight)>,
    mut objects: Query<&mut Transform, With<Movable>>,
    mut labels: Query<&mut Text>,
) {
    use KeyCode::*;
    let keys = keys.filter(|_| !blocked.is_some_and(|b| b.0));
    for (mut settings, mut exposure, mut ambient) in &mut views {
        if let Some(keys) = &keys {
            let step = |down, up| {
                if keys.just_pressed(up) {
                    1.
                } else if keys.just_pressed(down) {
                    -1.
                } else {
                    0.
                }
            };
            if keys.any_just_pressed([Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, KeyR]) {
                let p = &mut settings.camera;
                p.aperture_f_stops *= 2_f32.powf(step(Digit1, Digit2));
                p.shutter_speed_s *= 2_f32.powf(step(Digit3, Digit4));
                p.sensitivity_iso = (p.sensitivity_iso + 100. * step(Digit5, Digit6)).max(1.);
                if keys.just_pressed(KeyR) {
                    *p = default();
                }
                *exposure = Exposure::from_physical_camera(*p);
            }
            if keys.just_pressed(Space) {
                ambient.brightness = if ambient.brightness > 0. { 0. } else { 200. };
            }
        }
        if settings.is_changed() || ambient.is_changed() {
            if let Ok(mut label) = labels.get_mut(settings.readout) {
                let p = settings.camera;
                label.0 = format!(
                    "Ambient {} · f/{} · 1/{}s · ISO {}",
                    if ambient.brightness > 0. { "on" } else { "off" },
                    p.aperture_f_stops,
                    p.shutter_speed_s.recip(),
                    p.sensitivity_iso
                );
            }
        }
    }
    if let (Some(keys), Some(time)) = (keys, time) {
        let held = |key| if keys.pressed(key) { 1. } else { 0. };
        let direction = Vec3::new(
            held(ArrowRight) - held(ArrowLeft),
            held(ArrowUp) - held(ArrowDown),
            0.,
        );
        if direction != Vec3::ZERO {
            for mut object in &mut objects {
                object.translation += direction * time.delta_secs() * 2.;
            }
        }
    }
}
