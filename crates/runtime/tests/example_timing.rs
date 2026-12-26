//! Real and virtual sprite clocks and fixed-step movement from the Bevy examples.
use arcana_runtime::Velocity;
use bevy::{prelude::*, time::TimeUpdateStrategy};
use std::time::Duration;

fn advance(app: &mut App, millis: u64) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(millis)));
    app.update();
}

#[test]
fn virtual_time() {
    #[derive(Component)]
    struct WallClock;
    fn move_sprites(
        real: Res<Time<Real>>,
        game: Res<Time<Virtual>>,
        mut sprites: Query<(&mut Transform, Has<WallClock>), With<Sprite>>,
    ) {
        for (mut pose, unscaled) in &mut sprites {
            let elapsed = if unscaled { real.elapsed_secs() } else { game.elapsed_secs() };
            pose.translation.x = elapsed.sin() * 500.;
        }
    }
    let mut app = App::new();
    app.add_plugins(MinimalPlugins).add_systems(Update, move_sprites);
    let real = app.world_mut().spawn((Sprite::default(), WallClock)).id();
    let game = app.world_mut().spawn(Sprite::default()).id();
    advance(&mut app, 0);
    let check = |app: &App, wall: f32, scaled: f32| {
        for (id, t) in [(real, wall), (game, scaled)] {
            let x = app.world().get::<Transform>(id).unwrap().translation.x;
            assert!((x - t.sin() * 500.).abs() < 0.001);
        }
    };
    advance(&mut app, 100);
    check(&app, 0.1, 0.1);
    app.world_mut().resource_mut::<Time<Virtual>>().pause();
    advance(&mut app, 100);
    check(&app, 0.2, 0.1);
    let mut time = app.world_mut().resource_mut::<Time<Virtual>>();
    time.set_relative_speed(2.);
    time.unpause();
    advance(&mut app, 100);
    check(&app, 0.3, 0.3);
    app.world_mut().resource_mut::<Time<Virtual>>().set_relative_speed(0.5);
    advance(&mut app, 100);
    check(&app, 0.4, 0.35);
}

#[test]
fn physics_in_fixed_timestep() {
    #[derive(Component, Default)]
    struct Physics {
        input: Vec3,
        previous: Vec3,
        current: Vec3,
    }
    fn accumulate(keys: Res<ButtonInput<KeyCode>>, mut body: Single<&mut Physics>) {
        if keys.pressed(KeyCode::KeyD) {
            body.input += Vec3::X;
        }
        if keys.pressed(KeyCode::KeyW) {
            body.input -= Vec3::Z;
        }
    }
    fn simulate(time: Res<Time>, body: Single<(&mut Physics, &mut Velocity)>) {
        let (mut state, mut velocity) = body.into_inner();
        velocity.linear = std::mem::take(&mut state.input).normalize_or_zero() * 4.;
        state.previous = state.current;
        state.current += velocity.linear * time.delta_secs();
    }
    fn interpolate(time: Res<Time<Fixed>>, body: Single<(&Physics, &mut Transform)>) {
        let (state, mut pose) = body.into_inner();
        pose.translation = state.previous.lerp(state.current, time.overstep_fraction());
    }
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(Time::<Fixed>::from_hz(10.))
        .add_systems(FixedUpdate, simulate)
        .add_systems(RunFixedMainLoop, (
            accumulate.in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop),
            interpolate.in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
        ));
    let id = app.world_mut().spawn((Physics::default(), Velocity::default(), Transform::default())).id();
    advance(&mut app, 0);
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.press(KeyCode::KeyD);
    advance(&mut app, 40);
    assert_eq!(app.world().get::<Physics>(id).unwrap().current, Vec3::ZERO);
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release(KeyCode::KeyD);
    keys.press(KeyCode::KeyW);
    advance(&mut app, 85);
    let step = (Vec3::X - Vec3::Z).normalize() * 0.4;
    let position = |app: &App| app.world().get::<Transform>(id).unwrap().translation;
    assert!(app.world().get::<Physics>(id).unwrap().current.abs_diff_eq(step, 1e-6));
    assert!(position(&app).abs_diff_eq(step * 0.25, 1e-6));
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::KeyW);
    advance(&mut app, 50);
    assert!(position(&app).abs_diff_eq(step * 0.75, 1e-6));
    advance(&mut app, 125);
    assert!(position(&app).abs_diff_eq(step, 1e-6));
    assert_eq!(app.world().get::<Velocity>(id).unwrap().linear, Vec3::ZERO);
}
