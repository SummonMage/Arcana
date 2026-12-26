//! Fixed-step steering without changing the host app's fixed timestep.
use super::{BLUE, GOLD, RED, WORLD};
use crate::bevy_controls::ControlsBlocked;
use bevy::{camera::visibility::RenderLayers, prelude::*};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

const BOUNDS: Vec2 = Vec2::new(1200.0, 640.0);
const STEP: f32 = 1.0 / 60.0;

#[derive(Component)]
struct Pilot(Timer);

#[derive(Component)]
struct Enemy {
    target: Entity,
    turn_rate: Option<f32>,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, steer.after(super::setup));
}

pub(super) fn setup(
    commands: &mut Commands,
    root: Entity,
    camera: Entity,
    server: Option<&AssetServer>,
) {
    commands.entity(camera).insert((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::AutoMin {
                min_width: BOUNDS.x + 80.0,
                min_height: BOUNDS.y + 80.0,
            },
            ..OrthographicProjection::default_2d()
        }),
    ));

    let files = bevy::asset::io::file::FileAssetReader::new("assets");
    let mut ship = |path: &'static str, position: Vec2, color: Color| {
        let mut entity = commands.spawn((
            Transform::from_translation(position.extend(0.0)),
            RenderLayers::layer(WORLD),
            ChildOf(root),
        ));
        if let Some(server) = server.filter(|_| files.root_path().join(path).is_file()) {
            entity.insert(Sprite::from_image(server.load(path)));
        } else {
            // Keep the nose and heading visible without the optional Bevy assets.
            entity.insert(Sprite::from_color(color, Vec2::new(12.0, 40.0)));
            entity.with_children(|parent| {
                for side in [-1.0, 1.0] {
                    parent.spawn((
                        Sprite::from_color(color, Vec2::new(10.0, 34.0)),
                        Transform::from_xyz(side * 12.0, -4.0, 0.0)
                            .with_rotation(Quat::from_rotation_z(side * FRAC_PI_4)),
                        RenderLayers::layer(WORLD),
                    ));
                }
            });
        }
        entity.id()
    };
    let target = ship("textures/simplespace/ship_C.png", Vec2::ZERO, BLUE);
    let enemies = [
        (Vec2::new(-300.0, 0.0), None),
        (Vec2::new(0.0, -160.0), None),
        (Vec2::new(300.0, 0.0), Some(FRAC_PI_4)),
        (Vec2::new(0.0, 160.0), Some(FRAC_PI_2)),
    ]
    .map(|(position, turn_rate)| {
        let enemy = if turn_rate.is_some() {
            ship("textures/simplespace/enemy_B.png", position, RED)
        } else {
            ship("textures/simplespace/enemy_A.png", position, GOLD)
        };
        (enemy, Enemy { target, turn_rate })
    });
    commands
        .entity(target)
        .insert(Pilot(Timer::from_seconds(STEP, TimerMode::Repeating)));
    for (entity, enemy) in enemies {
        commands.entity(entity).insert(enemy);
    }
}

fn steer(
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut pilots: Query<(Entity, &mut Pilot, &mut Transform)>,
    mut enemies: Query<(&Enemy, &mut Transform), Without<Pilot>>,
) {
    let (Some(time), Some(keys)) = (time, keys) else {
        return;
    };
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let turn = keys.pressed(KeyCode::ArrowLeft) as i8 - keys.pressed(KeyCode::ArrowRight) as i8;
    for (id, mut pilot, mut pose) in &mut pilots {
        let ticks = pilot.0.tick(time.delta()).times_finished_this_tick();
        for _ in 0..ticks {
            pose.rotate_z(turn as f32 * PI * STEP);
            if keys.pressed(KeyCode::ArrowUp) {
                let forward = pose.rotation * Vec3::Y;
                let limit = (BOUNDS * 0.5).extend(0.0);
                pose.translation = (pose.translation + forward * 500.0 * STEP).clamp(-limit, limit);
            }
            for (enemy, mut ship) in &mut enemies {
                if enemy.target != id {
                    continue;
                }
                let delta = (pose.translation - ship.translation).truncate();
                if delta == Vec2::ZERO {
                    continue;
                }
                // Project onto the ship's axes; directly behind turns clockwise.
                let right = (ship.rotation * Vec3::X).truncate();
                let forward = (ship.rotation * Vec3::Y).truncate();
                let angle = (-right.dot(delta)).atan2(forward.dot(delta));
                let limit = enemy.turn_rate.map_or(PI, |rate| rate * STEP);
                ship.rotate_z(angle.clamp(-limit, limit));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn scene() -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, steer);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        let camera = world.spawn_empty().id();
        setup(&mut world.commands(), root, camera, None);
        world.flush();
        let player = world
            .query_filtered::<Entity, With<Pilot>>()
            .single(world)
            .unwrap();
        (app, player)
    }

    fn advance(app: &mut App, ticks: u32, held: &[KeyCode]) {
        let mut keys = ButtonInput::default();
        for &key in held {
            keys.press(key);
        }
        app.insert_resource(keys);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(STEP) * ticks);
        app.update();
    }

    #[test]
    fn arrows_turn_then_thrust_clamp_and_respect_blocked_controls() {
        use KeyCode::{ArrowLeft, ArrowRight, ArrowUp};
        let (mut app, player) = scene();
        let pose = |app: &App| *app.world().get::<Transform>(player).unwrap();
        app.insert_resource(ControlsBlocked(true));
        advance(&mut app, 30, &[ArrowLeft, ArrowUp]);
        assert_eq!(pose(&app), Transform::IDENTITY);
        app.insert_resource(ControlsBlocked(false));
        advance(&mut app, 30, &[ArrowLeft]);
        assert!((pose(&app).rotation * Vec3::Y).abs_diff_eq(Vec3::NEG_X, 0.0001));
        advance(&mut app, 6, &[ArrowUp, ArrowLeft, ArrowRight]);
        assert!(pose(&app)
            .translation
            .abs_diff_eq(Vec3::NEG_X * 50.0, 0.001));
        advance(&mut app, 80, &[ArrowUp]);
        assert_eq!(pose(&app).translation.x, -600.0);
        advance(&mut app, 30, &[ArrowRight]);
        advance(&mut app, 60, &[ArrowUp]);
        assert_eq!(pose(&app).translation.y, 320.0);
    }

    #[test]
    fn enemies_snap_or_turn_at_their_own_rates_and_stop_on_target() {
        let (mut app, player) = scene();
        advance(&mut app, 60, &[]);
        let world = app.world_mut();
        let mut enemies = world.query_filtered::<&Transform, With<Enemy>>();
        assert_eq!(enemies.iter(world).count(), 4);
        for ship in enemies.iter(world) {
            let expected = match ship.translation {
                p if p.x < 0.0 => Vec3::X,
                p if p.y < 0.0 => Vec3::Y,
                p if p.x > 0.0 => Quat::from_rotation_z(FRAC_PI_4) * Vec3::Y,
                _ => Vec3::X,
            };
            assert!((ship.rotation * Vec3::Y).abs_diff_eq(expected, 0.0001));
        }
        advance(&mut app, 90, &[]);
        for ship in enemies.iter(app.world()) {
            let facing = ship.rotation * Vec3::Y;
            assert!(facing.abs_diff_eq(-ship.translation.normalize(), 0.0001));
        }
        advance(&mut app, 1, &[KeyCode::ArrowLeft, KeyCode::ArrowUp]);
        let target = app.world().get::<Transform>(player).unwrap().translation;
        for ship in enemies.iter(app.world()) {
            if ship.translation.x < 0.0 || ship.translation.y < 0.0 {
                let facing = ship.rotation * Vec3::Y;
                assert!(facing.abs_diff_eq((target - ship.translation).normalize(), 0.0001));
            }
        }
    }
}
