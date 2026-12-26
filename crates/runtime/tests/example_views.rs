//! Headless camera examples: run Bevy's projection, transform, visibility and UI systems.

use bevy::{
    camera::{
        CameraPlugin, CameraProjection, CameraUpdateSystems, SubCameraView,
        visibility::{RenderLayers, VisibleEntities},
    },
    input::{
        ButtonState, InputPlugin,
        common_conditions::input_just_pressed,
        keyboard::{Key, KeyboardInput},
        mouse::{AccumulatedMouseMotion, MouseMotion},
    },
    mesh::MeshPlugin,
    picking::DefaultPickingPlugins,
    prelude::*,
    render::{camera::camera_system, texture::ManualTextureViews},
    sprite::SpritePlugin,
    text::TextPlugin,
    time::TimeUpdateStrategy,
    ui::{ComputedUiTargetCamera, UiPlugin},
    window::WindowPlugin,
};
use std::{any::TypeId, time::Duration};

fn scene() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        WindowPlugin {
            primary_window: Some(Window { resolution: (800, 600).into(), ..default() }),
            ..default()
        },
        InputPlugin,
        DefaultPickingPlugins,
        TransformPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
    .init_resource::<ManualTextureViews>()
    .add_systems(PostUpdate, camera_system.in_set(CameraUpdateSystems));
    app
}

fn visible<T: 'static>(app: &App, camera: Entity) -> &[Entity] {
    app.world().get::<VisibleEntities>(camera).unwrap().get(TypeId::of::<T>())
}

#[test]
fn _2d_top_down_camera() {
    #[derive(Component)]
    struct Player;

    fn move_player(
        keys: Res<ButtonInput<KeyCode>>,
        time: Res<Time>,
        mut player: Single<&mut Transform, With<Player>>,
    ) {
        let mut direction = Vec2::ZERO;
        if keys.pressed(KeyCode::KeyW) {
            direction.y += 1.;
        }
        if keys.pressed(KeyCode::KeyD) {
            direction.x += 1.;
        }
        player.translation += direction.normalize_or_zero().extend(0.) * 100. * time.delta_secs();
    }

    fn follow(
        time: Res<Time>,
        player: Single<&Transform, With<Player>>,
        mut camera: Single<&mut Transform, (With<Camera2d>, Without<Player>)>,
    ) {
        let target = player.translation.with_z(camera.translation.z);
        camera.translation.smooth_nudge(&target, 2., time.delta_secs());
    }

    let mut app = scene();
    app.add_systems(Update, (move_player, follow).chain());
    let player = app.world_mut().spawn((Player, Transform::default())).id();
    let camera = app.world_mut().spawn((Camera2d, Transform::from_xyz(0., 0., 10.))).id();
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.press(KeyCode::KeyW);
    keys.press(KeyCode::KeyD);
    app.update();
    let position = |app: &App, id| app.world().get::<GlobalTransform>(id).unwrap().translation();
    let destination = Vec2::ONE.normalize() * 10.;
    assert!(position(&app, player).truncate().abs_diff_eq(destination, 1e-5));
    let first = position(&app, camera);
    assert!(first.abs_diff_eq((destination * (1. - (-0.2_f32).exp())).extend(10.), 1e-5));
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
    app.update();
    let next = position(&app, camera);
    assert!(next.x > first.x && next.x < destination.x);
    assert_eq!(next.z, first.z);
}

#[test]
fn custom_projection() {
    #[derive(Clone, Debug, Default)]
    struct Oblique(PerspectiveProjection);

    impl Oblique {
        fn skew(mut matrix: Mat4) -> Mat4 {
            matrix.z_axis.x = 0.2;
            matrix.z_axis.y = 0.6;
            matrix
        }
    }

    impl CameraProjection for Oblique {
        fn get_clip_from_view(&self) -> Mat4 {
            Self::skew(self.0.get_clip_from_view())
        }

        fn get_clip_from_view_for_sub(&self, view: &SubCameraView) -> Mat4 {
            Self::skew(self.0.get_clip_from_view_for_sub(view))
        }

        fn update(&mut self, width: f32, height: f32) {
            self.0.update(width, height);
        }

        fn far(&self) -> f32 {
            self.0.far
        }

        fn get_frustum_corners(&self, near: f32, far: f32) -> [Vec3A; 8] {
            self.0.get_frustum_corners(near, far)
        }
    }

    let mut app = scene();
    let id = app.world_mut().spawn((Camera3d::default(), Projection::custom(Oblique::default()))).id();
    app.update();
    let project = |app: &App, point: Vec3| {
        let camera = app.world().get::<Camera>(id).unwrap();
        let transform = app.world().get::<GlobalTransform>(id).unwrap();
        let ndc = camera.world_to_ndc(transform, point).unwrap();
        assert!(camera.ndc_to_world(transform, ndc).unwrap().abs_diff_eq(point, 1e-5));
        ndc
    };
    let center = project(&app, -Vec3::Z * 5.);
    assert!(center.truncate().abs_diff_eq(Vec2::new(-0.2, -0.6), 1e-5));
    let offset = project(&app, Vec3::new(1., 1., -5.)) - center;
    assert!((offset.y / offset.x - 800. / 600.).abs() < 1e-5);
    app.world_mut().get_mut::<Camera>(id).unwrap().sub_camera_view = Some(SubCameraView {
        full_size: UVec2::new(800, 600),
        size: UVec2::new(400, 300),
        ..default()
    });
    app.update();
    assert!(project(&app, -Vec3::Z * 5.).abs_diff_eq(center, 1e-5));
    assert!((project(&app, Vec3::new(1., 1., -5.)) - center).abs_diff_eq(offset * 2., 1e-5));
}

#[test]
fn debug_frustum_culling() {
    let mut app = scene();
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Cuboid::from_length(1.));
    let camera = app.world_mut().spawn(Camera3d::default()).id();
    let objects = [-5., 5.].map(|z| {
        app.world_mut().spawn((Mesh3d(mesh.clone()), Transform::from_xyz(0., 0., z))).id()
    });
    for (eye, expected) in [(0., 0), (std::f32::consts::PI, 1)] {
        app.world_mut().get_mut::<Transform>(camera).unwrap().rotation = Quat::from_rotation_y(eye);
        app.update();
        assert_eq!(visible::<Mesh3d>(&app, camera), &[objects[expected]]);
        let frustum = app.world().get::<bevy::camera::primitives::Frustum>(camera).unwrap();
        for (index, entity) in objects.into_iter().enumerate() {
            let bounds = app.world().get::<bevy::camera::primitives::Aabb>(entity).unwrap();
            let transform = app.world().get::<GlobalTransform>(entity).unwrap();
            assert_eq!(frustum.intersects_obb(bounds, &transform.affine(), true, true), index == expected);
        }
    }
}

#[test]
fn first_person_view_model() {
    #[derive(Component)]
    struct Player;
    #[derive(Component)]
    struct WorldCamera;

    fn aim(
        mouse: Res<AccumulatedMouseMotion>,
        mut player: Single<&mut Transform, With<Player>>,
        keys: Res<ButtonInput<KeyCode>>,
        mut projection: Single<&mut Projection, With<WorldCamera>>,
    ) {
        player.rotate_y(-mouse.delta.x * 0.003);
        let Projection::Perspective(lens) = projection.as_mut() else {
            unreachable!()
        };
        if keys.pressed(KeyCode::ArrowUp) {
            lens.fov = (lens.fov - 1_f32.to_radians()).max(20_f32.to_radians());
        }
    }

    let mut app = scene();
    app.add_systems(Update, aim);
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Cuboid::from_length(0.2));
    let world = app.world_mut();
    let player = world.spawn((Player, Transform::from_xyz(0., 1., 0.), Visibility::default())).id();
    let lens = |degrees: f32| {
        Projection::Perspective(PerspectiveProjection { fov: degrees.to_radians(), ..default() })
    };
    let main = world.spawn((Camera3d::default(), WorldCamera, lens(90.), ChildOf(player))).id();
    let view = world
        .spawn((
            Camera3d::default(),
            Camera { order: 1, clear_color: ClearColorConfig::None, ..default() },
            lens(70.),
            RenderLayers::layer(1),
            ChildOf(player),
        ))
        .id();
    let arm = world
        .spawn((
            Mesh3d(mesh.clone()),
            Transform::from_xyz(0.2, -0.1, -0.5),
            RenderLayers::layer(1),
            ChildOf(player),
        ))
        .id();
    let object = world.spawn((Mesh3d(mesh), Transform::from_xyz(0., 1., -3.))).id();
    app.update();
    let matrix = |app: &App, id| app.world().get::<Camera>(id).unwrap().clip_from_view();
    let before = [matrix(&app, main), matrix(&app, view)];
    app.world_mut().write_message(MouseMotion { delta: Vec2::new(100., 0.) });
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowUp);
    app.update();
    assert!(matrix(&app, main).x_axis.x > before[0].x_axis.x);
    assert_eq!(matrix(&app, view), before[1]);
    assert_eq!(visible::<Mesh3d>(&app, main), &[object]);
    assert_eq!(visible::<Mesh3d>(&app, view), &[arm]);
    let global = |id| app.world().get::<GlobalTransform>(id).unwrap();
    assert_eq!(global(main), global(view));
    assert!(global(main).rotation().abs_diff_eq(Quat::from_rotation_y(-0.3), 1e-5));
    let relative = global(arm).reparented_to(global(view));
    assert!(relative.translation.abs_diff_eq(Vec3::new(0.2, -0.1, -0.5), 1e-5));
}

#[test]
fn _2d_screen_shake() {
    #[derive(Component)]
    struct Shake {
        original: Transform,
        trauma: f32,
    }

    fn reset(camera: Single<(&Shake, &mut Transform)>) {
        let (shake, mut transform) = camera.into_inner();
        *transform = shake.original;
    }

    fn impact(mut state: Single<&mut Shake>) {
        state.trauma = (state.trauma + 0.4).min(1.);
    }

    fn shake(time: Res<Time>, camera: Single<(&mut Shake, &mut Transform)>) {
        let (mut state, mut transform) = camera.into_inner();
        state.original = *transform;
        // Fixed noise samples isolate the trauma envelope and expose cumulative drift.
        let amplitude = state.trauma.powi(2);
        transform.translation += Vec3::new(0.5, -1., 0.) * 20. * amplitude;
        transform.rotate_z(10_f32.to_radians() * amplitude);
        state.trauma = (state.trauma - 0.5 * time.delta_secs()).max(0.);
    }

    let mut app = scene();
    app.add_systems(PreUpdate, reset)
        .add_systems(Update, impact.run_if(input_just_pressed(KeyCode::Space)))
        .add_systems(PostUpdate, shake.before(TransformSystems::Propagate));
    let original = Transform::from_xyz(3., 4., 10.);
    let camera = app.world_mut().spawn((Camera2d, Shake { original, trauma: 0. })).id();
    app.update();
    let world = app.world_mut();
    let window = world.query_filtered::<Entity, With<Window>>().single(world).unwrap();
    world.write_message(KeyboardInput {
        window,
        key_code: KeyCode::Space,
        logical_key: Key::Space,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
    });
    for trauma in [0.4_f32, 0.35, 0.3, 0.25, 0.2, 0.15, 0.1, 0.05, 0.] {
        app.update();
        let pose = app.world().get::<GlobalTransform>(camera).unwrap();
        let expected = original.translation + Vec3::new(10., -20., 0.) * trauma.powi(2);
        assert!(pose.translation().abs_diff_eq(expected, 1e-5));
        let roll = Quat::from_rotation_z(10_f32.to_radians() * trauma.powi(2));
        assert!(pose.rotation().abs_diff_eq(roll, 1e-5));
    }
    assert_eq!(app.world().get::<Shake>(camera).unwrap().trauma, 0.);
}

#[test]
fn _2d_on_ui() {
    // Headless SpritePlugin computes bounds but doesn't install the renderer's visibility class.
    #[derive(Component)]
    #[component(on_add = bevy::camera::visibility::add_visibility_class::<Sprite>)]
    struct TrackSprite;

    fn rotate(time: Res<Time>, mut sprite: Single<&mut Transform, With<Sprite>>) {
        sprite.rotation *= Quat::from_rotation_z(time.delta_secs() * 0.5)
            * Quat::from_rotation_y(time.delta_secs());
    }

    let mut app = scene();
    app.add_plugins((TextPlugin, SpritePlugin, UiPlugin)).add_systems(Update, rotate);
    let world = app.world_mut();
    let base = world.spawn((Camera2d, IsDefaultUiCamera)).id();
    let overlay = world
        .spawn((
            Camera2d,
            Camera { order: 1, clear_color: ClearColorConfig::None, ..default() },
            RenderLayers::layer(1),
        ))
        .id();
    let panel = world.spawn(Node { width: percent(100), height: percent(100), ..default() }).id();
    let sprite = world
        .spawn((
            Sprite::from_color(Color::WHITE, Vec2::splat(100.)),
            RenderLayers::layer(1),
            TrackSprite,
        ))
        .id();
    app.update();
    app.update();
    let world = app.world();
    assert_eq!(world.get::<ComputedUiTargetCamera>(panel).unwrap().get(), Some(base));
    assert_eq!(world.get::<ComputedNode>(panel).unwrap().size(), Vec2::new(800., 600.));
    let top = world.get::<Camera>(overlay).unwrap();
    assert!(top.order > world.get::<Camera>(base).unwrap().order);
    assert!(matches!(top.clear_color, ClearColorConfig::None));
    assert!(visible::<Sprite>(&app, base).is_empty());
    assert_eq!(visible::<Sprite>(&app, overlay), &[sprite]);
    let rotated = Quat::from_rotation_z(0.05) * Quat::from_rotation_y(0.1);
    assert!(world.get::<GlobalTransform>(sprite).unwrap().rotation().abs_diff_eq(rotated, 1e-5));
}
