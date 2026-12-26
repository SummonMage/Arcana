//! Authored motion sampled from a fixed pose in both Studio and the windowed player.

use arcana_project::bevy_motion::{Motion, KIND};
use bevy::prelude::*;

use crate::scene::{ControlledCube, PlatformCollider};

#[derive(Component)]
#[require(Transform)]
pub struct BevyMotion {
    base: Transform,
    motion: Motion,
}

/// Use the last authored motion, just as Studio does when editing a component.
pub fn motion_for(def: &arcana_project::Entity) -> Option<Motion> {
    def.components
        .iter()
        .rev()
        .find(|c| c.kind == KIND)
        .and_then(|c| Motion::from_data(&c.data))
}

/// Call after spawning visuals so any mesh-specific scale is part of the base pose.
pub fn attach(entity: &mut EntityWorldMut, def: &arcana_project::Entity) {
    if let Some(motion) = motion_for(def) {
        let base = entity.get::<Transform>().copied().unwrap_or_default();
        entity.insert(BevyMotion { base, motion });
    }
}

type Decorative = (Without<ControlledCube>, Without<PlatformCollider>);

/// Leave gameplay transforms to the controller and platform collision systems.
pub fn animate(time: Res<Time>, mut tracks: Query<(&BevyMotion, &mut Transform), Decorative>) {
    let seconds = time.elapsed_secs_f64();
    for (track, mut pose) in &mut tracks {
        *pose = sample(track.base, &track.motion, seconds);
    }
}

// Reduce in f64 before converting to Bevy's f32 to keep long runs smooth.
fn phase(seconds: f64, hz: f64) -> f32 {
    ((seconds * hz).fract() * std::f64::consts::TAU) as f32
}

fn rotation(seconds: f64, axis: [f32; 3], degrees_per_second: f32) -> Quat {
    Quat::from_axis_angle(
        Vec3::from_array(axis).normalize(),
        phase(seconds, f64::from(degrees_per_second) / 360.0),
    )
}

/// Sample from the authored pose, never the previous frame's transform.
pub fn sample(pose: Transform, motion: &Motion, seconds: f64) -> Transform {
    sample_since(pose, motion, seconds, seconds)
}

pub fn sample_since(
    mut pose: Transform,
    motion: &Motion,
    seconds: f64,
    path_seconds: f64,
) -> Transform {
    use arcana_project::bevy_motion::{Easing, Playback};
    if let Some(orbit) = &motion.orbit {
        let center = Vec3::from_array(orbit.center);
        let turn = rotation(seconds, orbit.axis, orbit.degrees_per_second);
        pose.translation = center + turn * (pose.translation - center);
    }
    if let Some(spin) = &motion.spin {
        pose.rotation *= rotation(seconds, spin.axis, spin.degrees_per_second);
    }
    if let Some(bob) = &motion.bob {
        let offset = bob.amplitude * phase(seconds, bob.hz.into()).sin();
        pose.translation += Vec3::from_array(bob.axis).normalize() * offset;
    }
    if let Some(path) = &motion.path {
        let t = path_seconds / f64::from(path.seconds);
        let progress = match path.playback {
            Playback::Once => t.clamp(0., 1.),
            Playback::Loop => t.rem_euclid(1.),
            Playback::PingPong => 1. - (t.rem_euclid(2.) - 1.).abs(),
        };
        let segments = path.points.len() - 1;
        let position = progress * segments as f64;
        let i = (position as usize).min(segments - 1);
        let u = (position - i as f64) as f32;
        let curve = match path.ease {
            Easing::Linear => None,
            Easing::SineInOut => Some(EaseFunction::SineInOut),
            Easing::QuadIn => Some(EaseFunction::QuadraticIn),
            Easing::QuadOut => Some(EaseFunction::QuadraticOut),
            Easing::CubicInOut => Some(EaseFunction::CubicInOut),
            Easing::Smoothstep => Some(EaseFunction::SmoothStep),
            Easing::BounceOut => Some(EaseFunction::BounceOut),
        };
        let u = curve.and_then(|f| f.sample(u)).unwrap_or(u);
        pose.translation += Vec3::from(path.points[i]).lerp(Vec3::from(path.points[i + 1]), u);
    }
    if let Some(breathe) = &motion.breathe {
        pose.scale *= 1.0 + breathe.amplitude * phase(seconds, breathe.hz.into()).sin();
    }
    pose
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_interpolates_offsets_and_respects_endpoints_without_drift() {
        for (mode, expected) in [("once", 13.), ("loop", 10.), ("ping_pong", 13.)] {
            let motion = Motion::from_data(&serde_json::json!({"path":{
                "points":[[0,0,0],[1,0,0],[3,0,0]],"seconds":2,"playback":mode,"ease":"quad_in"
            }}))
            .unwrap();
            let x = |t| {
                sample(Transform::from_xyz(10., 0., 0.), &motion, t)
                    .translation
                    .x
            };
            assert_eq!(x(0.5), 10.25);
            assert_eq!(x(1.), 11.);
            assert_eq!(x(2.), expected);
            if mode == "ping_pong" {
                assert_eq!(x(3.5), x(0.5));
            }
        }
        for points in [serde_json::json!([]), serde_json::json!([[0, 0, 0]])] {
            assert!(
                Motion::from_data(&serde_json::json!({"path":{"points":points,"seconds":2}}))
                    .is_none()
            );
        }
    }
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn composes_world_orbit_and_bob_with_local_spin_and_relative_scale() {
        let motion = Motion::from_data(&json!({
            "orbit":{"center":[1,0,0],"axis":[0,2,0],"degrees_per_second":90},
            "spin":{"axis":[0,0,3],"degrees_per_second":-90},
            "bob":{"axis":[4,0,0],"amplitude":2,"hz":0.25},
            "breathe":{"amplitude":0.25,"hz":0.75}
        }))
        .unwrap();
        let base = Transform::from_xyz(4.0, 1.0, 0.0)
            .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::new(2.0, 3.0, 4.0));
        let pose = sample(base, &motion, 1.0);
        assert!(pose
            .translation
            .abs_diff_eq(Vec3::new(3.0, 1.0, -3.0), 1e-5));
        assert!((pose.rotation * Vec3::X).abs_diff_eq(Vec3::NEG_Z, 1e-5));
        assert_eq!(pose.scale, base.scale * 0.75);
        assert_eq!(sample(base, &motion, 4.0), base);
    }

    #[test]
    fn animates_from_spawned_pose_without_drift_or_moving_gameplay_entities() {
        let def = arcana_project::Entity {
            id: arcana_project::EntityId("decor".into()),
            prefab: None,
            components: vec![arcana_project::Component {
                kind: KIND.into(),
                data: json!({
                    "bob":{"amplitude":2,"hz":1},
                    "breathe":{"amplitude":0.5,"hz":1}
                }),
            }],
        };
        let mut time = Time::<()>::default();
        time.advance_by(Duration::from_millis(250));
        let mut app = App::new();
        app.insert_resource(time).add_systems(Update, animate);
        let base = Transform::from_xyz(1.0, 2.0, 3.0).with_scale(Vec3::new(2.0, 4.0, 6.0));
        let mut spawn = || {
            let mut entity = app.world_mut().spawn(base);
            attach(&mut entity, &def);
            entity.id()
        };
        let decor = spawn();
        let player = spawn();
        let platform = spawn();
        app.world_mut().entity_mut(player).insert(ControlledCube(
            arcana_project::PlayerController {
                spawn: [0.0; 3],
                size: 1.0,
                speed: 4.0,
            },
        ));
        app.world_mut()
            .entity_mut(platform)
            .insert(PlatformCollider(arcana_project::WalkablePlatform {
                top: [0.0; 3],
                size: [1.0; 2],
            }));

        app.update();
        app.update();
        let pose = |id| *app.world().get::<Transform>(id).unwrap();
        assert_eq!(
            pose(decor),
            Transform::from_xyz(1.0, 4.0, 3.0).with_scale(Vec3::new(3.0, 6.0, 9.0))
        );
        assert_eq!(pose(player), base);
        assert_eq!(pose(platform), base);
    }
}
