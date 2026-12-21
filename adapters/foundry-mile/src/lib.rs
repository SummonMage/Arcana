//! A thin Foundry Mile adapter: run a project's race through Foundry Mile's
//! circuit vehicle.
//!
//! The project format is the same one the example app loads: `arcana.toml`,
//! `scene.json` and `race.json`. Vehicle handling, the circuit geometry and the
//! simulation itself stay in Foundry Mile; this crate only maps a race's
//! ordered checkpoints onto the circuit's gates in order, enforces the race's
//! time limit, and reports what happened.
//!
//! The race's first checkpoint is satisfied by crossing gate 0, the second by
//! crossing gate 1, and so on. A race with more checkpoints than the circuit
//! has gates cannot be expressed here and is rejected.

use std::path::Path;

use arcana_project::{load_project, validate_race, Race};
use foundry_mile::{Car, Input, COURSE};

/// Simulated milliseconds per tick — the same pace the workspace checks use.
pub const TICK_MS: u64 = 33;

/// One race checkpoint satisfied by crossing a circuit gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointPass {
    /// Index of the race checkpoint, in `race.json` order.
    pub race_checkpoint: usize,
    /// Index of the [`foundry_mile::COURSE`] gate that satisfied it.
    pub gate: usize,
    /// Tick the crossing was detected on.
    pub tick: u64,
    /// Simulated milliseconds since the run started when the gate was crossed.
    pub elapsed_ms: u64,
}

/// How a race run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    /// Every checkpoint in order was crossed.
    Finished { elapsed_ms: u64 },
    /// The race's time limit was reached before the last checkpoint.
    TimedOut { limit_ms: u64 },
    /// The tick budget was exhausted before the race finished or timed out.
    TicksExhausted { ticks: u64 },
}

/// The result of driving a race through Foundry Mile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaceRun {
    /// The checkpoint crossings, in the order they happened.
    pub passes: Vec<CheckpointPass>,
    /// How the run ended.
    pub outcome: RunOutcome,
}

/// Why a race could not be run.
#[derive(Debug)]
pub enum AdapterError {
    /// The project could not be loaded from disk.
    Project(arcana_project::ProjectError),
    /// The project has no `race.json`.
    NoRace,
    /// The race failed validation against the scene.
    Invalid(arcana_project::Report),
    /// The race names more checkpoints than the circuit has gates.
    MoreCheckpointsThanGates { race: usize, gates: usize },
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Project(e) => write!(f, "project error: {e}"),
            Self::NoRace => write!(f, "the project has no race.json"),
            Self::Invalid(report) => {
                write!(f, "the race is invalid: {}", report.issues.len())
            }
            Self::MoreCheckpointsThanGates { race, gates } => write!(
                f,
                "the race names {race} checkpoints but the circuit has {gates} gates"
            ),
        }
    }
}

impl std::error::Error for AdapterError {}

/// Load a project and run its race through Foundry Mile.
///
/// The project must contain a valid race; the race is validated against the
/// scene before anything is driven.
pub fn run_race(project_dir: &Path, max_ticks: u64) -> Result<RaceRun, AdapterError> {
    let project = load_project(project_dir).map_err(AdapterError::Project)?;
    let race = project.race.as_ref().ok_or(AdapterError::NoRace)?;
    let report = validate_race(race, &project.scene);
    if !report.is_valid() {
        return Err(AdapterError::Invalid(report));
    }
    drive_race(race, max_ticks)
}

/// Drive `race` through Foundry Mile's circuit vehicle.
///
/// The race's ordered checkpoints map onto the circuit's gates in order: the
/// first checkpoint is satisfied by crossing gate 0, and so on. Vehicle
/// handling and the simulation itself belong to Foundry Mile; the driver here
/// steers toward the next gate, cuts across the inside of a corner when the
/// approach changes direction, and lifts off above 8 m/s. The run is
/// deterministic in the car's state.
pub fn drive_race(race: &Race, max_ticks: u64) -> Result<RaceRun, AdapterError> {
    if race.checkpoints.len() > COURSE.len() {
        return Err(AdapterError::MoreCheckpointsThanGates {
            race: race.checkpoints.len(),
            gates: COURSE.len(),
        });
    }
    if race.checkpoints.is_empty() {
        return Ok(RaceRun {
            passes: Vec::new(),
            outcome: RunOutcome::Finished { elapsed_ms: 0 },
        });
    }

    let mut car = Car::new(1);
    let mut driver = Driver::default();
    let mut passes = Vec::new();

    for tick in 0..max_ticks {
        let gate = car.next;
        car.update(&driver.input(&car), TICK_MS, tick * TICK_MS);
        let elapsed_ms = (tick + 1) * TICK_MS;
        // A pass on the deadline counts, but a tick ending after it cannot.
        if let Some(limit_ms) = race.time_limit_ms {
            if elapsed_ms > limit_ms {
                return Ok(RaceRun {
                    passes,
                    outcome: RunOutcome::TimedOut { limit_ms },
                });
            }
        }
        if car.next != gate {
            passes.push(CheckpointPass {
                race_checkpoint: passes.len(),
                gate,
                tick,
                elapsed_ms,
            });
            if passes.len() == race.checkpoints.len() {
                return Ok(RaceRun {
                    passes,
                    outcome: RunOutcome::Finished { elapsed_ms },
                });
            }
        }
        if let Some(limit_ms) = race.time_limit_ms {
            if elapsed_ms == limit_ms {
                return Ok(RaceRun {
                    passes,
                    outcome: RunOutcome::TimedOut { limit_ms },
                });
            }
        }
    }
    Ok(RaceRun {
        passes,
        outcome: RunOutcome::TicksExhausted { ticks: max_ticks },
    })
}

/// The adapter's test driver: steer toward the next gate, cut across the
/// inside of a corner when the approach changes direction, and lift off above
/// 8 m/s. Deterministic in car state.
#[derive(Default)]
struct Driver {
    corner: Option<usize>,
}

impl Driver {
    fn input(&mut self, car: &Car) -> Input {
        let (mut target, dir) = COURSE[car.next];
        let (prev, approach) = COURSE[(car.next + COURSE.len() - 1) % COURSE.len()];
        if approach != dir && self.corner != Some(car.next) {
            let cross = prev + dir * 48.;
            if cross.distance(car.position()) > 10. {
                target = cross;
            } else {
                self.corner = Some(car.next);
            }
        }
        if target.distance(car.position()) < 6. {
            target += dir * 12.;
        }
        let delta = (target - car.position()).to_angle() - car.angle;
        let delta = delta.sin().atan2(delta.cos());
        let steer = if delta.abs() < 0.05 {
            0
        } else {
            delta.signum() as i8
        };
        let throttle = if car.speed < 8. { 1 } else { 0 };
        Input {
            steer,
            throttle,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::EntityId;

    fn example_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/driving/project")
    }

    /// A scratch copy of the example project's manifest and scene, so tests can
    /// mutate it without touching the example.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arcana-foundry-mile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scenes")).expect("temp dir");
        std::fs::copy(example_dir().join("arcana.toml"), dir.join("arcana.toml"))
            .expect("manifest");
        std::fs::copy(
            example_dir().join("scenes/main.scene.json"),
            dir.join("scenes/main.scene.json"),
        )
        .expect("scene");
        dir
    }

    fn race_with(count: usize, time_limit_ms: Option<u64>) -> Race {
        Race {
            checkpoints: (0..count)
                .map(|i| EntityId(format!("checkpoint-{}", i + 1)))
                .collect(),
            time_limit_ms,
            behaviors: Vec::new(),
        }
    }

    #[test]
    fn the_example_race_finishes_through_foundry_mile() {
        let run = run_race(&example_dir(), 3_000).expect("the example race runs");
        assert_eq!(
            run.outcome,
            RunOutcome::Finished {
                elapsed_ms: run.passes.last().unwrap().elapsed_ms
            }
        );
        assert_eq!(run.passes.len(), 3);
        for (index, pass) in run.passes.iter().enumerate() {
            assert_eq!(pass.race_checkpoint, index);
            assert_eq!(pass.gate, index);
            assert!(pass.elapsed_ms > 0);
        }
        assert!(run
            .passes
            .windows(2)
            .all(|w| w[0].elapsed_ms < w[1].elapsed_ms));
        assert!(run.passes.windows(2).all(|w| w[0].tick < w[1].tick));
    }

    #[test]
    fn the_example_race_is_deterministic() {
        let first = run_race(&example_dir(), 3_000).expect("the example race runs");
        let second = run_race(&example_dir(), 3_000).expect("the example race runs");
        assert_eq!(first, second);
    }

    #[test]
    fn the_time_limit_ends_the_run() {
        let race = race_with(3, Some(TICK_MS));
        let run = drive_race(&race, 3_000).expect("the race drives");
        assert_eq!(run.outcome, RunOutcome::TimedOut { limit_ms: TICK_MS });
        assert!(run.passes.is_empty());
    }

    #[test]
    fn finish_must_not_exceed_a_between_tick_deadline() {
        let baseline = drive_race(&race_with(1, None), 3_000).unwrap();
        let finish = baseline.passes[0].elapsed_ms;
        assert_eq!(
            drive_race(&race_with(1, Some(finish)), 3_000).unwrap(),
            baseline
        );
        let late = drive_race(&race_with(1, Some(finish - 1)), 3_000).unwrap();
        assert_eq!(
            late.outcome,
            RunOutcome::TimedOut {
                limit_ms: finish - 1
            }
        );
        assert!(late.passes.is_empty());
    }

    #[test]
    fn an_empty_race_finishes_immediately() {
        let run = drive_race(&race_with(0, None), 10).expect("the race drives");
        assert_eq!(run.outcome, RunOutcome::Finished { elapsed_ms: 0 });
        assert!(run.passes.is_empty());
    }

    #[test]
    fn more_checkpoints_than_gates_is_rejected() {
        let error =
            drive_race(&race_with(COURSE.len() + 1, None), 10).expect_err("too many checkpoints");
        match error {
            AdapterError::MoreCheckpointsThanGates { race, gates } => {
                assert_eq!(race, COURSE.len() + 1);
                assert_eq!(gates, COURSE.len());
            }
            other => panic!("expected a checkpoint-count error, got {other:?}"),
        }
    }

    #[test]
    fn a_project_without_a_race_is_rejected() {
        let dir = scratch("no-race");
        let error = run_race(&dir, 10).expect_err("no race");
        assert!(matches!(error, AdapterError::NoRace));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_invalid_race_is_rejected_before_driving() {
        let dir = scratch("invalid-race");
        std::fs::write(
            dir.join("race.json"),
            r#"{"checkpoints": ["ghost"], "time_limit_ms": 1000, "behaviors": []}"#,
        )
        .expect("race");
        let error = run_race(&dir, 10).expect_err("invalid race");
        match error {
            AdapterError::Invalid(report) => assert!(report
                .issues
                .iter()
                .any(|issue| issue.message.contains("does not match a scene entity"))),
            other => panic!("expected an invalid race, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
