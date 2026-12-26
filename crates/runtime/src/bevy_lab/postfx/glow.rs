use super::*;
use crate::bevy_controls::ControlsBlocked;
use crate::bevy_lab::flat_extra::{bloom_status, tune_bloom};
use bevy::{core_pipeline::tonemapping::Tonemapping, post_process::bloom::Bloom};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Component)]
pub(super) struct Readout(Entity);
#[derive(Component)]
pub(super) struct Bouncing;

pub(super) fn setup(world: &mut World, root: Entity, camera: Entity, changes: &mut CameraChanges) {
    let mut host = world.get_mut::<Camera>(camera).unwrap();
    let clear = host.clear_color.clone();
    host.clear_color = ClearColorConfig::Custom(Color::BLACK);
    changes.0.push(Box::new(move |world| {
        if let Some(mut host) = world.get_mut::<Camera>(camera) {
            host.clear_color = clear;
        }
    }));
    changes.set(world, camera, Hdr);
    changes.set(world, camera, Tonemapping::TonyMcMapface);
    changes.set(world, camera, Transform::from_xyz(-2., 2.5, 5.).looking_at(Vec3::ZERO, Vec3::Y));
    changes.set(world, camera, Bloom::NATURAL);
    world.spawn((
        ChildOf(root), Readout(camera), Text::new(bloom_status(&Bloom::NATURAL)),
        TextFont { font_size: FontSize::Px(13.), ..default() },
        Node { position_type: PositionType::Absolute, left: px(12), bottom: px(12), ..default() },
        BackgroundColor(Color::srgba(0., 0., 0., 0.7)), Pickable::IGNORE,
    ));
    let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
    let colors = [
        LinearRgba::rgb(0., 0., 150.),
        LinearRgba::rgb(1000., 1000., 1000.),
        LinearRgba::rgb(50., 0., 0.),
        LinearRgba::BLACK,
    ].map(|emissive| materials.add(StandardMaterial { emissive, base_color: Color::BLACK, ..default() }));
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Sphere::new(0.4).mesh().ico(5).unwrap());
    for x in -5..5 {
        for z in -5..5 {
            let mut hash = DefaultHasher::new();
            (x, z).hash(&mut hash);
            let index = ((hash.finish().wrapping_add(3) % 6) as usize).min(3);
            let scale = [0.5, 0.1, 1., 1.5][index];
            world.spawn((
                ChildOf(root), Bouncing, Mesh3d(mesh.clone()), MeshMaterial3d(colors[index].clone()),
                Transform::from_xyz(x as f32 * 2., 0., z as f32 * 2.).with_scale(Vec3::splat(scale)),
            ));
        }
    }
}

pub(super) fn update(
    mut commands: Commands,
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut spheres: Query<&mut Transform, With<Bouncing>>,
    mut cameras: Query<Option<&mut Bloom>, With<Camera3d>>,
    mut labels: Query<(&Readout, &mut Text)>,
) {
    for mut transform in &mut spheres {
        let p = transform.translation;
        transform.translation.y = (p.x + p.z + time.elapsed_secs()).sin();
    }
    let Some(keys) = keys.filter(|_| !blocked.is_some_and(|b| b.0)) else { return };
    for (readout, mut label) in &mut labels {
        let Ok(effect) = cameras.get_mut(readout.0) else { continue };
        let status = match (effect, keys.just_pressed(KeyCode::Space)) {
            (Some(_), true) => {
                commands.entity(readout.0).remove::<Bloom>();
                "Space: Bloom off".to_owned()
            }
            (None, true) => {
                commands.entity(readout.0).insert(Bloom::NATURAL);
                bloom_status(&Bloom::NATURAL)
            }
            (Some(mut bloom), false) => {
                tune_bloom(&mut bloom, &keys, time.delta_secs());
                bloom_status(&bloom)
            }
            (None, false) => continue,
        };
        if label.0 != status { label.0 = status; }
    }
}

#[test]
fn bloom_bounces_one_hundred_shared_spheres_and_restores_the_host() {
    let mut app = App::new();
    app.init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Time>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(Update, update);
    let world = app.world_mut();
    let root = world.spawn_empty().id();
    let camera = world.spawn((Camera3d::default(), Bloom { intensity: 0.8, ..default() })).id();
    super::setup(world, root, camera, "bloom_3d");
    assert_eq!(world.resource::<Assets<Mesh>>().len(), 1);
    world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Space);
    app.update();
    let world = app.world_mut();
    let mut positions = world.query_filtered::<&Transform, With<Bouncing>>();
    assert_eq!(positions.iter(world).count(), 100);
    assert!(positions.iter(world).any(|t| t.translation.y > 0.5));
    assert!(world.get::<Bloom>(camera).is_none());
    world.despawn(root);
    world.flush();
    assert_eq!(positions.iter(world).count(), 0);
    assert_eq!(world.get::<Bloom>(camera).unwrap().intensity, 0.8);
    assert_eq!(world.get::<Transform>(camera).unwrap().translation, Vec3::ZERO);
}
