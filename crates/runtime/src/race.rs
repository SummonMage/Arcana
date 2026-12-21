//! Checkpoint detection and timing for a data-driven race.
//!
//! A race is an ordered list of checkpoints (stable [`EntityId`] references into
//! the scene), a time limit and the behaviors it supports — data, not code. This
//! module is the replay half: given a racer's trajectory, it detects which
//! checkpoints the racer passed, in order, and times each passage. No compiler
//! or inference call is needed to replay a race.
//!
//! # Checkpoint passage
//!
//! A checkpoint counts as passed when the racer comes within a passage radius of
//! its position. Checkpoints must be passed **in order**: reaching a later
//! checkpoint's position before an earlier one does not count until the earlier
//! one has been passed. Each passage is recorded at the first tick the racer is
//! within radius of it, and a checkpoint is never counted twice.

use arcana_project::{EntityId, Race, Scene};
use bevy::math::Vec3;
use std::time::Duration;

/// A checkpoint the racer passed, with the tick and time at which it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointHit {
    /// The stable id of the checkpoint that was passed.
    pub checkpoint: EntityId,
    /// The fixed tick at which the racer passed it.
    pub tick: usize,
    /// The simulation time in milliseconds at which it was passed.
    pub time_ms: u64,
}

/// The timing result of replaying a race over a trajectory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RaceTiming {
    /// The checkpoints the racer passed, in order.
    pub hits: Vec<CheckpointHit>,
    /// Whether the racer passed every checkpoint in order.
    pub completed: bool,
    /// The tick at which the race finished, if it completed.
    pub finish_tick: Option<usize>,
    /// The simulation time in milliseconds at which the race finished.
    pub finish_time_ms: Option<u64>,
}

/// The world-space radius within which a racer counts as passing a checkpoint.
///
/// A racer that comes within this distance of a checkpoint's position is recorded
/// as having passed it. The radius keeps detection tolerant of the racer not
/// landing exactly on the checkpoint between fixed ticks.
pub const DEFAULT_PASSAGE_RADIUS: f32 = 1.0;

/// Detect checkpoint passages along a racer's trajectory.
///
/// `checkpoints` are the ordered `(id, position)` pairs to pass through, and
/// `trajectory` is the racer's position at each fixed tick. A checkpoint counts
/// as passed when the racer comes within `radius` of its position; checkpoints
/// must be passed in order, and each is recorded at the first tick the racer is
/// within radius of it. A checkpoint already passed is never re-counted.
///
/// The returned [`RaceTiming`] records each passage with its tick and simulation
/// time (`tick * timestep_ms`), and reports completion when every checkpoint was
/// passed in order.
#[must_use]
pub fn detect_checkpoints(
    checkpoints: &[(EntityId, Vec3)],
    trajectory: &[Vec3],
    radius: f32,
    timestep_ms: u64,
) -> RaceTiming {
    detect_with_timestep(
        checkpoints,
        trajectory,
        radius,
        Duration::from_millis(timestep_ms),
    )
}

fn detect_with_timestep(
    checkpoints: &[(EntityId, Vec3)],
    trajectory: &[Vec3],
    radius: f32,
    timestep: Duration,
) -> RaceTiming {
    let mut hits = Vec::new();
    let mut next = 0;
    for (tick, position) in trajectory.iter().enumerate() {
        if next >= checkpoints.len() {
            break;
        }
        let (_, checkpoint_position) = &checkpoints[next];
        if position.distance(*checkpoint_position) <= radius {
            hits.push(CheckpointHit {
                checkpoint: checkpoints[next].0.clone(),
                tick,
                time_ms: u64::try_from(
                    timestep.as_nanos().saturating_mul(tick as u128) / 1_000_000,
                )
                .unwrap_or(u64::MAX),
            });
            next += 1;
        }
    }
    let completed = !checkpoints.is_empty() && next == checkpoints.len();
    let finish_tick = if completed {
        hits.last().map(|hit| hit.tick)
    } else {
        None
    };
    let finish_time_ms = if completed {
        hits.last().map(|hit| hit.time_ms)
    } else {
        None
    };
    RaceTiming {
        hits,
        completed,
        finish_tick,
        finish_time_ms,
    }
}

/// Resolve a race's checkpoint references to their world positions in `scene`.
///
/// Returns the `(id, position)` pairs for the checkpoints that resolve to a scene
/// entity carrying a `Transform`, in the race's checkpoint order. A checkpoint
/// whose entity is missing, or whose entity has no `Transform`, is skipped —
/// [`Race::checkpoints`] holds stable references, so resolution goes through the
/// scene rather than runtime entity handles.
#[must_use]
pub fn resolve_checkpoint_positions(race: &Race, scene: &Scene) -> Vec<(EntityId, Vec3)> {
    race.checkpoints
        .iter()
        .filter_map(|id| scene_position(scene, id).map(|position| (id.clone(), position)))
        .collect()
}

/// Replay a race over a trajectory: resolve the race's checkpoints against the
/// scene, then detect passages along the racer's positions.
///
/// This is the replay half of a data-driven race. The race (its checkpoint order,
/// from the project) and the racer's movement (the trajectory) are data, so a
/// hand-authored race can be replayed without a compiler or an inference call.
///
/// # Errors
///
/// This function is infallible; an unresolvable checkpoint is skipped by
/// [`resolve_checkpoint_positions`] rather than failing the replay.
#[must_use]
pub fn replay_race(
    race: &Race,
    scene: &Scene,
    trajectory: &[Vec3],
    radius: f32,
    timestep_ms: u64,
) -> RaceTiming {
    replay_race_with_timestep(
        race,
        scene,
        trajectory,
        radius,
        Duration::from_millis(timestep_ms),
    )
}

/// Replay with the runner's full timestep, rounding down to milliseconds only
/// after accumulating the elapsed simulation time.
#[must_use]
pub fn replay_race_with_timestep(
    race: &Race,
    scene: &Scene,
    trajectory: &[Vec3],
    radius: f32,
    timestep: Duration,
) -> RaceTiming {
    let checkpoints = resolve_checkpoint_positions(race, scene);
    detect_with_timestep(&checkpoints, trajectory, radius, timestep)
}

/// The world position of the scene entity with stable id `id`, if it carries a
/// `Transform`.
fn scene_position(scene: &Scene, id: &EntityId) -> Option<Vec3> {
    scene
        .entities
        .iter()
        .find(|entity| entity.id == *id)?
        .components
        .iter()
        .find(|component| component.kind == "Transform")
        .and_then(|component| crate::scene::parse_transform(&component.data))
        .map(|transform| transform.translation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::{Component, Entity};

    /// A scene entity carrying a `Transform` at `position`.
    fn entity_at(id: &str, position: Vec3) -> Entity {
        Entity {
            id: EntityId(id.into()),
            prefab: None,
            components: vec![Component {
                kind: "Transform".into(),
                data: serde_json::json!({ "translation": [position.x, position.y, position.z] }),
            }],
        }
    }

    /// A straight-line trajectory along `-Z`, one point every 5 units.
    ///
    /// Point `i` sits at `z = -5i`, so a checkpoint at `z = -5k` is reached at
    /// tick `k`.
    fn straight_trajectory(points: usize) -> Vec<Vec3> {
        (0..points)
            .map(|i| Vec3::new(0.0, 0.0, -(i as f32) * 5.0))
            .collect()
    }

    #[test]
    fn checkpoints_are_detected_in_order_and_timed() {
        let checkpoints = vec![
            (EntityId("gate-0".into()), Vec3::new(0.0, 0.0, -10.0)),
            (EntityId("gate-1".into()), Vec3::new(0.0, 0.0, -20.0)),
            (EntityId("gate-2".into()), Vec3::new(0.0, 0.0, -30.0)),
        ];
        // The racer reaches z=-10 at tick 2, z=-20 at tick 4, z=-30 at tick 6.
        let trajectory = straight_trajectory(7);

        let timing = detect_checkpoints(&checkpoints, &trajectory, DEFAULT_PASSAGE_RADIUS, 100);

        assert!(timing.completed, "the racer passed every checkpoint");
        assert_eq!(
            timing.hits.len(),
            3,
            "every checkpoint is recorded exactly once: {:?}",
            timing.hits
        );
        assert_eq!(timing.hits[0].checkpoint, EntityId("gate-0".into()));
        assert_eq!(timing.hits[0].tick, 2);
        assert_eq!(timing.hits[0].time_ms, 200);
        assert_eq!(timing.hits[1].checkpoint, EntityId("gate-1".into()));
        assert_eq!(timing.hits[1].tick, 4);
        assert_eq!(timing.hits[2].checkpoint, EntityId("gate-2".into()));
        assert_eq!(timing.hits[2].tick, 6);
        assert_eq!(timing.finish_tick, Some(6));
        assert_eq!(timing.finish_time_ms, Some(600));

        let fixed = detect_with_timestep(
            &checkpoints,
            &straight_trajectory(7),
            DEFAULT_PASSAGE_RADIUS,
            crate::DEFAULT_TIMESTEP,
        );
        assert_eq!(fixed.hits[0].time_ms, 33);
        assert_eq!(fixed.finish_time_ms, Some(100));
    }

    #[test]
    fn a_later_checkpoint_does_not_count_before_an_earlier_one() {
        // The racer reaches the second checkpoint's position (z=-30) at tick 1,
        // before the first (z=-10). It must not count until the first is passed.
        let checkpoints = vec![
            (EntityId("gate-0".into()), Vec3::new(0.0, 0.0, -10.0)),
            (EntityId("gate-1".into()), Vec3::new(0.0, 0.0, -30.0)),
        ];
        let trajectory = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, -30.0), // at gate-1's position, but gate-0 is next
            Vec3::new(0.0, 0.0, -20.0),
            Vec3::new(0.0, 0.0, -10.0), // gate-0 passed here
            Vec3::new(0.0, 0.0, -20.0),
            Vec3::new(0.0, 0.0, -30.0), // gate-1 passed here
        ];

        let timing = detect_checkpoints(&checkpoints, &trajectory, DEFAULT_PASSAGE_RADIUS, 100);

        assert!(timing.completed);
        assert_eq!(timing.hits.len(), 2);
        assert_eq!(timing.hits[0].checkpoint, EntityId("gate-0".into()));
        assert_eq!(
            timing.hits[0].tick, 3,
            "gate-0 counts only after it is reached in order"
        );
        assert_eq!(timing.hits[1].checkpoint, EntityId("gate-1".into()));
        assert_eq!(timing.hits[1].tick, 5, "gate-1 counts after gate-0");
        assert_eq!(timing.finish_tick, Some(5));
    }

    #[test]
    fn an_incomplete_trajectory_is_not_completed() {
        let checkpoints = vec![
            (EntityId("gate-0".into()), Vec3::new(0.0, 0.0, -10.0)),
            (EntityId("gate-1".into()), Vec3::new(0.0, 0.0, -30.0)),
        ];
        // The racer stops at z=-15, never reaching gate-1.
        let trajectory = straight_trajectory(4); // z = 0, -5, -10, -15

        let timing = detect_checkpoints(&checkpoints, &trajectory, DEFAULT_PASSAGE_RADIUS, 100);

        assert!(
            !timing.completed,
            "the racer never reached the last checkpoint"
        );
        assert_eq!(timing.hits.len(), 1, "only gate-0 was passed");
        assert_eq!(timing.hits[0].checkpoint, EntityId("gate-0".into()));
        assert_eq!(timing.finish_tick, None);
        assert_eq!(timing.finish_time_ms, None);
    }

    #[test]
    fn replay_resolves_scene_checkpoints_and_times_the_race() {
        let scene = Scene {
            name: "test".into(),
            entities: vec![
                entity_at("gate-0", Vec3::new(0.0, 0.0, -10.0)),
                entity_at("gate-1", Vec3::new(0.0, 0.0, -20.0)),
                entity_at("gate-2", Vec3::new(0.0, 0.0, -30.0)),
            ],
        };
        let race = Race {
            checkpoints: vec![
                EntityId("gate-0".into()),
                EntityId("gate-1".into()),
                EntityId("gate-2".into()),
            ],
            time_limit_ms: Some(1_000),
            behaviors: vec!["lap-timing".into()],
        };

        let timing = replay_race(
            &race,
            &scene,
            &straight_trajectory(7),
            DEFAULT_PASSAGE_RADIUS,
            100,
        );

        assert!(timing.completed);
        assert_eq!(timing.hits.len(), 3);
        // The resolved checkpoints are the scene entities, in the race's order.
        assert_eq!(timing.hits[0].checkpoint, EntityId("gate-0".into()));
        assert_eq!(timing.hits[0].tick, 2);
        assert_eq!(timing.finish_tick, Some(6));
        assert_eq!(timing.finish_time_ms, Some(600));
    }

    #[test]
    fn replay_skips_a_checkpoint_that_does_not_resolve() {
        // gate-1 is referenced by the race but absent from the scene, so it is
        // skipped rather than failing the replay.
        let scene = Scene {
            name: "test".into(),
            entities: vec![
                entity_at("gate-0", Vec3::new(0.0, 0.0, -10.0)),
                entity_at("gate-2", Vec3::new(0.0, 0.0, -30.0)),
            ],
        };
        let race = Race {
            checkpoints: vec![
                EntityId("gate-0".into()),
                EntityId("gate-1".into()), // missing from the scene
                EntityId("gate-2".into()),
            ],
            ..Default::default()
        };

        let timing = replay_race(
            &race,
            &scene,
            &straight_trajectory(7),
            DEFAULT_PASSAGE_RADIUS,
            100,
        );

        // gate-0 and gate-2 are still passed; the missing gate-1 is skipped.
        assert!(timing.completed);
        assert_eq!(timing.hits.len(), 2);
        assert_eq!(timing.hits[0].checkpoint, EntityId("gate-0".into()));
        assert_eq!(timing.hits[1].checkpoint, EntityId("gate-2".into()));
    }

    #[test]
    fn resolve_checkpoint_positions_preserves_race_order() {
        let scene = Scene {
            name: "test".into(),
            entities: vec![
                entity_at("gate-0", Vec3::new(0.0, 0.0, -10.0)),
                entity_at("gate-1", Vec3::new(0.0, 0.0, -20.0)),
            ],
        };
        // The race lists the gates in reverse scene order; resolution follows the
        // race's order, not the scene's.
        let race = Race {
            checkpoints: vec![EntityId("gate-1".into()), EntityId("gate-0".into())],
            ..Default::default()
        };

        let resolved = resolve_checkpoint_positions(&race, &scene);
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].0, EntityId("gate-1".into()));
        assert_eq!(resolved[1].0, EntityId("gate-0".into()));
    }
}
