use super::*;
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    color::palettes::css::{BLUE, GREEN, RED, YELLOW},
    input::mouse::AccumulatedMouseMotion,
};

#[derive(Component)]
pub(super) struct Demo {
    camera: Entity,
    scenes: [Entity; 5],
    current: usize,
    settings: OrderIndependentTransparencySettings,
}

pub(super) fn setup(world: &mut World, root: Entity, camera: Entity) {
    world.entity_mut(camera).insert((DepthPrepass, Transform::from_xyz(0., 0., 10.)));
    let scenes = std::array::from_fn(|i| {
        let visibility = if i == 0 { Visibility::Inherited } else { Visibility::Hidden };
        world.spawn((ChildOf(root), Transform::default(), visibility)).id()
    });
    world.entity_mut(root).insert(Demo { camera, scenes, current: 0, settings: default() });
    if !world.contains_resource::<Assets<Mesh>>() || !world.contains_resource::<Assets<StandardMaterial>>() {
        return;
    }
    let [balls, quads, occlusion, grid, rings] = scenes;
    let mut meshes = world.resource_mut::<Assets<Mesh>>();
    let sphere = meshes.add(Sphere::new(2.));
    let quad = meshes.add(Rectangle::new(3., 3.));
    let cube = meshes.add(Cuboid::default());
    let torus = meshes.add(Torus::new(2., 3.));
    let mut paint = |color: Srgba, alpha_mode, two_sided| {
        world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color: color.into(),
            alpha_mode,
            cull_mode: if two_sided { None } else { StandardMaterial::default().cull_mode },
            ..default()
        })
    };
    let ball_paints = [
        paint(RED.with_alpha(0.25), AlphaMode::Blend, false),
        paint(GREEN.with_alpha(0.25), AlphaMode::Premultiplied, false),
        paint(BLUE.with_alpha(0.25), AlphaMode::Add, false),
    ];
    let planes = [
        (RED.with_alpha(0.5), 1., -0.1, 0.),
        (BLUE.with_alpha(0.8), 0.5, 0.2, -0.5),
        (GREEN.with_green(1.).with_alpha(0.5), 0., 0.4, -1.),
        (YELLOW.with_alpha(0.3), -0.5, 0.6, -1.1),
        (BLUE.with_alpha(0.2), -0.8, 0.8, -1.2),
    ].map(|(color, x, y, z)| (paint(color, AlphaMode::Blend, true), Vec3::new(x, y, z)));
    let opaque = paint(Srgba::rgb(0.8, 0.7, 0.6), AlphaMode::Opaque, false);
    let glass = paint(RED.with_alpha(0.5), AlphaMode::Blend, false);
    let tint = paint(BLUE.with_alpha(0.4), AlphaMode::Blend, false);
    // Use the lab's standard material pipeline for the intersecting rings.
    let ring_paints = [RED, YELLOW, GREEN].map(|color| paint(color.with_alpha(0.5), AlphaMode::Blend, true));
    let mut spawn = |parent, mesh: &Handle<Mesh>, material, transform: Transform| {
        world.spawn((ChildOf(parent), Mesh3d(mesh.clone()), MeshMaterial3d(material), transform));
    };
    for (material, (x, y)) in ball_paints.into_iter().zip([(-1., 0.75), (0., -0.75), (1., 0.75)]) {
        spawn(balls, &sphere, material, Transform::from_xyz(x, y, 0.));
    }
    let turn = Quat::from_rotation_y(0.5);
    for (material, position) in planes {
        spawn(quads, &quad, material, Transform::from_rotation(turn).with_translation(turn * position));
    }
    for (x, z) in [(-2.5, 2.), (0., 1.), (2.5, -2.)] {
        spawn(occlusion, &cube, opaque.clone(), Transform::from_xyz(x, 0., z));
        spawn(occlusion, &sphere, glass.clone(), Transform::from_xyz(x, 0., 0.).with_scale(Vec3::splat(0.5)));
    }
    for i in 0..27 {
        let p = Vec3::new((i % 3) as f32, (i / 3 % 3) as f32, (i / 9) as f32);
        spawn(grid, &cube, tint.clone(), Transform::from_translation((p - Vec3::ONE) * 2.));
    }
    let rotations = [Quat::from_rotation_z(0.4), Quat::from_rotation_z(1.), Quat::from_rotation_x(1.)];
    for (material, rotation) in ring_paints.into_iter().zip(rotations) {
        spawn(rings, &torus, material, Transform::from_rotation(rotation));
    }
}

pub(super) fn input(
    mut commands: Commands,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    motion: Option<Res<AccumulatedMouseMotion>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut demos: Query<&mut Demo>,
    mut cameras: Query<(&mut Transform, Has<OrderIndependentTransparencySettings>, Has<DepthPrepass>)>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let pressed = |key| keys.as_ref().is_some_and(|k| k.just_pressed(key));
    let step = pressed(KeyCode::KeyS) as isize - pressed(KeyCode::KeyA) as isize;
    let quality = pressed(KeyCode::ArrowUp) as i32 - pressed(KeyCode::ArrowDown) as i32;
    let drag = buttons.is_some_and(|b| b.pressed(MouseButton::Left));
    let dx = motion.filter(|_| drag).map_or(0., |m| m.delta.x);
    for mut demo in &mut demos {
        let Ok((mut transform, enabled, depth)) = cameras.get_mut(demo.camera) else { continue };
        if dx != 0. {
            let angle = -dx * std::f32::consts::PI / 600.;
            transform.rotate_around(Vec3::ZERO, Quat::from_rotation_y(angle));
        }
        if step != 0 {
            commands.entity(demo.scenes[demo.current]).insert(Visibility::Hidden);
            demo.current = (demo.current as isize + step).rem_euclid(demo.scenes.len() as isize) as usize;
            commands.entity(demo.scenes[demo.current]).insert(Visibility::Inherited);
        }
        let mut camera = commands.entity(demo.camera);
        if pressed(KeyCode::KeyD) {
            if depth {
                camera.remove::<DepthPrepass>();
            } else {
                camera.insert(DepthPrepass);
            }
        }
        if quality != 0 || pressed(KeyCode::KeyT) {
            let count = &mut demo.settings.sorted_fragment_max_count;
            *count = count.saturating_add_signed(quality).clamp(1, 32);
            if enabled ^ pressed(KeyCode::KeyT) {
                camera.insert(demo.settings);
            } else {
                camera.remove::<OrderIndependentTransparencySettings>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_orbit_and_scene_changes_are_gated_and_scoped() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .insert_resource(ControlsBlocked(true))
            .add_systems(Update, input);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        let settings = OrderIndependentTransparencySettings::default();
        let camera = world.spawn(settings).id();
        setup(world, root, camera);
        let scenes = world.get::<Demo>(root).unwrap().scenes;
        for key in [KeyCode::KeyT, KeyCode::KeyD, KeyCode::KeyA, KeyCode::ArrowUp] {
            world.resource_mut::<ButtonInput<KeyCode>>().press(key);
        }
        world.resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        world.resource_mut::<AccumulatedMouseMotion>().delta.x = 300.;
        app.update();
        assert_eq!(app.world().get::<Demo>(root).unwrap().current, 0);
        assert_eq!(app.world().get::<Transform>(camera).unwrap().translation, Vec3::Z * 10.);
        app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
        app.update();
        let world = app.world_mut();
        assert!(world.get::<OrderIndependentTransparencySettings>(camera).is_none());
        assert!(world.get::<DepthPrepass>(camera).is_none());
        assert!(world.get::<Transform>(camera).unwrap().translation.x < -9.9);
        assert_eq!(world.get::<Visibility>(scenes[0]), Some(&Visibility::Hidden));
        assert_eq!(world.get::<Visibility>(scenes[4]), Some(&Visibility::Inherited));
        let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(KeyCode::KeyT);
        keys.press(KeyCode::KeyS);
        app.update();
        let world = app.world_mut();
        let restored = world.get::<OrderIndependentTransparencySettings>(camera).unwrap();
        assert_eq!(restored.sorted_fragment_max_count, settings.sorted_fragment_max_count + 1);
        assert_eq!(world.get::<Demo>(root).unwrap().current, 0);
        world.despawn(root);
        assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 0);
    }
}
