use super::*;
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    curve::cubic_splines::LinearSpline,
    post_process::auto_exposure::AutoExposureCompensationCurve,
};

#[derive(Component)]
pub(super) struct Meter {
    camera: Entity,
    preview: Entity,
    mask: Handle<Image>,
    compensation: Handle<AutoExposureCompensationCurve>,
}

pub(super) fn setup(world: &mut World, root: Entity, camera: Entity) -> AutoExposure {
    // A center-weighted luminance map, generated locally for both exported players.
    let mask = world.get_resource_mut::<Assets<Image>>().map(|mut images| {
        let pixels = (0..64 * 64).flat_map(|i| {
            let x = (i % 64) as f32 - 31.5;
            let y = (i / 64) as f32 - 31.5;
            let w = (255. * (1. - (x*x + y*y) / 1024.).max(0.).powi(2)) as u8;
            [w, w, w, 255]
        }).collect();
        images.add(Image::new(
            Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
            TextureDimension::D2, pixels, TextureFormat::Rgba8Unorm, default(),
        ))
    }).unwrap_or_default();
    let compensation = world.get_resource_mut::<Assets<AutoExposureCompensationCurve>>()
        .map(|mut curves| curves.add(AutoExposureCompensationCurve::from_curve(
            LinearSpline::new([vec2(-4., -2.), vec2(0., 0.), vec2(2., 0.)]),
        ).expect("ascending luminance samples")))
        .unwrap_or_default();
    let preview = world.spawn((
        ChildOf(root), ImageNode::new(mask.clone()), Visibility::Hidden, Pickable::IGNORE,
        Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() },
    )).id();
    world.entity_mut(root).insert(Meter {
        camera, preview, mask: mask.clone(), compensation: compensation.clone(),
    });
    AutoExposure {
        metering_mask: mask, compensation_curve: compensation, ..default()
    }
}

pub(super) fn input(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    time: Res<Time>,
    blocked: Option<Res<ControlsBlocked>>,
    meters: Query<&Meter>,
    mut cameras: Query<(&mut AutoExposure, &mut Transform)>,
    mut previews: Query<&mut Visibility, With<ImageNode>>,
) {
    let keys = keys.filter(|_| !blocked.is_some_and(|b| b.0));
    let pressed = |key| keys.as_ref().is_some_and(|k| k.just_pressed(key));
    for meter in &meters {
        let Ok((mut exposure, mut camera)) = cameras.get_mut(meter.camera) else { continue };
        if pressed(KeyCode::KeyC) {
            exposure.compensation_curve = if exposure.compensation_curve == meter.compensation {
                default()
            } else {
                meter.compensation.clone()
            };
        }
        if pressed(KeyCode::KeyM) {
            exposure.metering_mask = if exposure.metering_mask == meter.mask {
                default()
            } else {
                meter.mask.clone()
            };
        }
        let held = |key| keys.as_ref().is_some_and(|k| k.pressed(key));
        if let Ok(mut visibility) = previews.get_mut(meter.preview) {
            *visibility = if held(KeyCode::KeyV) { Visibility::Visible } else { Visibility::Hidden };
        }
        let turn = held(KeyCode::ArrowLeft) as i32 - held(KeyCode::ArrowRight) as i32;
        if turn != 0 {
            camera.rotate_around(Vec3::ZERO, Quat::from_rotation_y(time.delta_secs() * turn as f32));
        }
    }
}

#[test]
fn mask_preview_and_curve_are_independent_and_scoped() {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Time>()
        .init_resource::<Assets<AutoExposureCompensationCurve>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(Update, input);
    let world = app.world_mut();
    let camera = world.spawn(Camera3d::default()).id();
    let root = world.spawn_empty().id();
    let exposure = setup(world, root, camera);
    let preview = world.get::<Meter>(root).unwrap().preview;
    assert_ne!(exposure.metering_mask, Handle::default());
    assert_ne!(exposure.compensation_curve, Handle::default());
    world.entity_mut(camera).insert(exposure);
    let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
    keys.press(KeyCode::KeyM);
    keys.press(KeyCode::KeyV);
    app.update();
    let world = app.world_mut();
    assert_eq!(world.get::<Visibility>(preview), Some(&Visibility::Visible));
    let exposure = world.get::<AutoExposure>(camera).unwrap();
    assert_eq!(exposure.metering_mask, Handle::default());
    assert_ne!(exposure.compensation_curve, Handle::default());
    world.despawn(root);
    assert!(world.get_entity(preview).is_err());
}
