//! Stateful animation shared by the live editor and windowed player.
use crate::bevy_controls::{self, ControlsBlocked};
use arcana_project::bevy_playback::{self, Clock, Track};
use bevy::prelude::*;
use std::time::Duration;

pub fn plugin(app: &mut App) {
    app.add_systems(FixedUpdate, fixed_tick)
        .add_systems(Update, update.after(bevy_controls::update));
}

pub fn track_for(def: &arcana_project::Entity) -> Option<Track> {
    let component = def.components.iter().find(|c| c.kind == bevy_playback::KIND)?;
    bevy_playback::parse(&component.data)
}

#[derive(Component)]
#[require(Transform)]
pub struct Playback {
    base: Transform,
    target: Option<Entity>,
    state: State,
}

enum State {
    Follow(f32),
    Physics { previous: Vec3, current: Vec3, speed: f32 },
    Jump(Timer, bool),
    Timer(Timer),
    Virtual(Time<Virtual>),
    Real(Duration),
    Fixed,
    Comparison,
}

impl Playback {
    pub fn new(track: Track, base: Transform, target: Option<Entity>) -> Self {
        let state = match track {
            Track::Follow { decay, .. } => State::Follow(decay),
            Track::Physics { speed } => State::Physics {
                previous: base.translation,
                current: base.translation,
                speed,
            },
            Track::Jump { seconds } => {
                State::Jump(Timer::from_seconds(seconds, TimerMode::Repeating), false)
            }
            Track::Timer { seconds, repeating } => {
                let mode = if repeating { TimerMode::Repeating } else { TimerMode::Once };
                State::Timer(Timer::from_seconds(seconds, mode))
            }
            Track::Clock { source } => match source {
                Clock::Virtual => {
                    let mut clock = Time::<Virtual>::default();
                    clock.set_relative_speed(2.);
                    State::Virtual(clock)
                }
                Clock::Real => State::Real(Duration::ZERO),
                Clock::Fixed => State::Fixed,
                Clock::Comparison => State::Comparison,
            },
        };
        Self { base, target, state }
    }
}

fn fixed_tick(
    fixed: Res<Time<Fixed>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut tracks: Query<(&mut Playback, &mut Transform)>,
) {
    let keys = keys.filter(|_| !blocked.is_some_and(|b| b.0));
    for (mut playback, mut pose) in &mut tracks {
        if matches!(playback.state, State::Fixed) {
            pose.translation.x = playback.base.translation.x + 2. * fixed.elapsed_secs().sin();
            info!("FixedUpdate: {:?}, step {:?}", fixed.elapsed(), fixed.delta());
        } else if let State::Physics { previous, current, speed } = &mut playback.state {
            *previous = *current;
            if let Some(keys) = &keys {
                let held = |key| u8::from(keys.pressed(key)) as f32;
                let input = Vec3::new(
                    held(KeyCode::KeyD) - held(KeyCode::KeyA),
                    held(KeyCode::KeyW) - held(KeyCode::KeyS),
                    0.,
                );
                *current += input.normalize_or_zero() * *speed * fixed.delta_secs();
            }
        }
    }
}

fn update(
    time: Res<Time>,
    real: Res<Time<Real>>,
    virtual_time: Res<Time<Virtual>>,
    fixed: Res<Time<Fixed>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut tracks: Query<(Entity, &mut Playback)>,
    mut poses: Query<&mut Transform>,
) {
    let keys = keys.filter(|_| !blocked.is_some_and(|b| b.0));
    for (entity, mut playback) in &mut tracks {
        let Ok(mut pose) = poses.get_mut(entity) else { continue };
        let x = playback.base.translation.x;
        match &mut playback.state {
            State::Jump(timer, right) => {
                if timer.tick(time.delta()).times_finished_this_tick() % 2 == 1 {
                    *right = !*right;
                }
                pose.translation.x = x + if *right { 4. } else { 0. };
            }
            State::Timer(timer) => {
                let count = timer.tick(time.delta()).times_finished_this_tick();
                if count > 0 {
                    info!("{:?} timer finished {count} time(s)", timer.mode());
                }
                pose.translation.x = x + 4. * timer.fraction();
            }
            State::Virtual(clock) => {
                if let Some(keys) = &keys {
                    if keys.just_pressed(KeyCode::Space) {
                        clock.toggle();
                    }
                    for (key, delta) in [(KeyCode::ArrowUp, 1.), (KeyCode::ArrowDown, -1.)] {
                        if keys.just_pressed(key) {
                            clock.set_relative_speed((clock.relative_speed() + delta).round().clamp(0.25, 5.));
                        }
                    }
                }
                // Never pause the editor or unrelated scene entities.
                bevy::time::update_virtual_time(&mut Time::default(), clock, &real);
                pose.translation.x = x + 2. * clock.elapsed_secs().sin();
            }
            State::Real(elapsed) => {
                *elapsed += real.delta();
                pose.translation.x = x + 2. * elapsed.as_secs_f32().sin();
            }
            State::Fixed => info!("Update: {:?}, delta {:?}", time.elapsed(), time.delta()),
            State::Physics { previous, current, .. } => {
                pose.translation = previous.lerp(*current, fixed.overstep_fraction());
            }
            State::Comparison => {
                info!("Real: {:?}, Virtual: {:?}, Fixed: {:?}",
                    real.elapsed(), virtual_time.elapsed(), fixed.elapsed());
                pose.translation.x = x + 2. * virtual_time.elapsed_secs().sin();
            }
            State::Follow(_) => {}
        }
    }

    // Resolve after all targets have moved, independent of archetype iteration order.
    for (entity, playback) in &tracks {
        let (State::Follow(decay), Some(target)) = (&playback.state, playback.target) else {
            continue;
        };
        let Ok(position) = poses.get(target).map(|pose| pose.translation) else { continue };
        if let Ok(mut pose) = poses.get_mut(entity) {
            pose.translation.smooth_nudge(&position, *decay, time.delta_secs());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::time::TimeUpdateStrategy;

    fn app(milliseconds: u64) -> App {
        let mut app = App::new();
        app.add_plugins((bevy::time::TimePlugin, plugin))
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(Time::<Fixed>::from_hz(10.))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(milliseconds)));
        app.update();
        app
    }

    fn spawn(app: &mut App, x: f32, track: Track, target: Option<Entity>) -> Entity {
        let base = Transform::from_xyz(x, 0., 0.);
        app.world_mut().spawn((base, Playback::new(track, base, target))).id()
    }

    fn x(app: &App, id: Entity) -> f32 {
        app.world().get::<Transform>(id).unwrap().translation.x
    }

    #[test]
    fn follower_uses_the_current_target_not_the_previous_frame() {
        let mut app = app(125);
        let target = spawn(&mut app, -2., Track::Jump { seconds: 0.25 }, None);
        let follower = spawn(
            &mut app,
            -2.,
            Track::Follow { target: "ball".into(), decay: 2. },
            Some(target),
        );
        app.update();
        assert_eq!(x(&app, follower), -2.);
        app.update();
        assert_eq!(x(&app, target), 2.);
        let expected = 2. - 4. * (-0.25_f32).exp();
        assert!((x(&app, follower) - expected).abs() < 1e-5);
    }

    #[test]
    fn one_shot_stays_finished_while_repeating_timer_wraps() {
        let mut app = app(100);
        let [once, repeating] = [false, true].map(|repeating| {
            spawn(&mut app, -2., Track::Timer { seconds: 0.25, repeating }, None)
        });
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(x(&app, once), 2.);
        assert!((x(&app, repeating) + 1.2).abs() < 1e-5);
        app.update();
        assert_eq!(x(&app, once), 2.);
    }

    #[test]
    fn pause_and_speed_are_local_and_respect_editor_focus() {
        let mut app = app(50);
        let [real, local, comparison] = [Clock::Real, Clock::Virtual, Clock::Comparison]
            .map(|source| spawn(&mut app, 0., Track::Clock { source }, None));
        let press = |app: &mut App, key| {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        };
        press(&mut app, KeyCode::Space);
        app.insert_resource(ControlsBlocked(true));
        app.update();
        let initial = x(&app, local);
        assert!((initial - 2. * 0.1_f32.sin()).abs() < 1e-5);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        press(&mut app, KeyCode::Space);
        app.insert_resource(ControlsBlocked(false));
        app.update();
        assert_eq!(x(&app, local), initial);
        assert!(x(&app, real) > 0.);
        assert_eq!(x(&app, real), x(&app, comparison));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        press(&mut app, KeyCode::Space);
        press(&mut app, KeyCode::ArrowUp);
        app.update();
        assert!((x(&app, local) - 2. * 0.25_f32.sin()).abs() < 1e-5);
        assert_eq!(app.world().resource::<Time<Virtual>>().relative_speed(), 1.);
    }

    #[test]
    fn fixed_travel_is_independent_of_render_rate() {
        for frame_ms in [20, 50, 125, 200] {
            let mut app = app(frame_ms);
            let body = spawn(&mut app, 0., Track::Physics { speed: 2. }, None);
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyD);
            for _ in 0..1000 / frame_ms {
                app.update();
            }
            // Interpolation displays one fixed interval behind the simulation.
            assert!((x(&app, body) - 1.8).abs() < 1e-5, "{frame_ms} ms");
        }
    }

    #[test]
    fn physics_interpolates_only_completed_fixed_steps() {
        let mut app = app(75);
        let body = spawn(&mut app, 1., Track::Physics { speed: 2. }, None);
        let fixed = spawn(&mut app, 0., Track::Clock { source: Clock::Fixed }, None);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyD);
        app.update();
        assert_eq!(x(&app, body), 1.);
        assert_eq!(x(&app, fixed), 0.);
        app.update();
        assert!((x(&app, body) - 1.1).abs() < 1e-5);
        assert!((x(&app, fixed) - 2. * 0.1_f32.sin()).abs() < 1e-5);
        app.insert_resource(ControlsBlocked(true));
        app.update();
        assert!((x(&app, body) - 1.2).abs() < 1e-5);
    }
}
