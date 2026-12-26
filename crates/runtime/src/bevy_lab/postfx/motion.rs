use super::*;
use crate::bevy_controls::ControlsBlocked;

#[derive(Component)]
pub(super) struct Rig {
    camera: Entity,
    subject: Entity,
    pub(super) chase: bool,
}

pub(super) fn setup(world: &mut World, root: Entity, camera: Entity) {
    let subject = world.spawn((ChildOf(root), Transform::default())).id();
    world.entity_mut(root).insert(Rig { camera, subject, chase: false });
    if !world.contains_resource::<Assets<Mesh>>() || !world.contains_resource::<Assets<StandardMaterial>>() {
        return;
    }
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(1., 0.55, 1.8));
    let paint = world.resource_mut::<Assets<StandardMaterial>>().add(Color::srgb(1., 0.32, 0.08));
    world.entity_mut(subject).insert((Mesh3d(mesh), MeshMaterial3d(paint)));
    // Stationary posts make relative motion visible in chase mode.
    let post = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(0.25, 1.8, 0.25));
    let white = world.resource_mut::<Assets<StandardMaterial>>().add(Color::WHITE);
    for i in 0..16 {
        let angle = std::f32::consts::TAU * i as f32 / 16.;
        world.spawn((
            ChildOf(root), Mesh3d(post.clone()), MeshMaterial3d(white.clone()),
            Transform::from_xyz(3.5 * angle.cos(), 0., 3.5 * angle.sin()),
        ));
    }
}

pub(super) fn drive(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut rigs: Query<&mut Rig>,
    mut transforms: Query<&mut Transform>,
) {
    let switch = !blocked.is_some_and(|b| b.0) && keys.is_some_and(|k| k.just_pressed(KeyCode::Space));
    for mut rig in &mut rigs {
        let Ok([mut camera, mut subject]) = transforms.get_many_mut([rig.camera, rig.subject]) else {
            continue;
        };
        rig.chase ^= switch;
        let orbit = Quat::from_rotation_y(time.elapsed_secs() * 1.4);
        let position = orbit * Vec3::X * 2.;
        *subject = Transform::from_translation(position).with_rotation(orbit);
        let eye = if rig.chase {
            position + orbit * Vec3::new(0., 2., 5.)
        } else {
            Vec3::new(6., 4., 8.)
        };
        *camera = Transform::from_translation(eye).looking_at(position, Vec3::Y);
    }
}
