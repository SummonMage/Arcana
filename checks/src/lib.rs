//! Arcana cross-checks.
//!
//! This crate captures reproducible Foundry Mile workloads — the reference
//! traffic the engine is benchmarked and replayed against, plus a recorded
//! race drive with its fixed input script, checkpoint sequence and final race
//! state. Foundry Mile stays in its own repository; the workloads reference a
//! recorded revision rather than copying the game in, so a baseline run can be
//! reproduced exactly.
//!
//! The headless record covers simulated time and race state; frame times and
//! memory belong to a desktop app run and are recorded there.

use foundry_mile::{traffic, Car, Input, COURSE};
use serde::{Deserialize, Serialize};

/// A captured traffic pose: the deterministic state of one civilian vehicle.
#[derive(Debug, Clone, PartialEq)]
pub struct Pose {
    pub id: usize,
    pub x: f32,
    pub y: f32,
    pub forward_x: f32,
    pub forward_y: f32,
    pub yielding: bool,
}

/// A captured Foundry Mile traffic workload: every civilian pose at a fixed
/// simulation time, given a fixed set of player cars.
///
/// `traffic::sample` is pure and deterministic — sampling the same snapshot
/// twice, or jumping straight to it, yields identical poses — so a capture is
/// reproducible across runs and across revisions of the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct TrafficWorkload {
    pub time_ms: u64,
    pub poses: Vec<Pose>,
}

/// Capture the Foundry Mile traffic workload at a fixed time and player set.
///
/// The player cars only influence yielding; the road network and clock fully
/// determine the civilian poses, so the same `(time_ms, players)` always
/// produces the same [`TrafficWorkload`].
pub fn capture_traffic(time_ms: u64, players: &[Car]) -> TrafficWorkload {
    let poses = traffic::sample(time_ms, players)
        .map(|civilian| Pose {
            id: civilian.id,
            x: civilian.position.x,
            y: civilian.position.y,
            forward_x: civilian.forward.x,
            forward_y: civilian.forward.y,
            yielding: civilian.yielding,
        })
        .collect();
    TrafficWorkload { time_ms, poses }
}

/// A captured Foundry Mile drive: traffic poses sampled at a fixed sequence of
/// simulation times, each `step_ms` apart, starting at `start_ms`.
///
/// `traffic::sample` is pure — the same `(start_ms, step_ms, ticks, players)`
/// always yields the same sequence — so a drive recorded once can be replayed
/// and compared pose-for-pose in a later run.
#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
    pub samples: Vec<TrafficWorkload>,
}

/// Record a Foundry Mile traffic drive of `ticks` samples, `step_ms` apart.
pub fn capture_drive(start_ms: u64, step_ms: u64, ticks: u64, players: &[Car]) -> Drive {
    let samples = (0..ticks)
        .map(|tick| capture_traffic(start_ms + tick * step_ms, players))
        .collect();
    Drive { samples }
}

/// Simulated milliseconds stepped per race tick.
pub const RACE_TICK_MS: u64 = 33;

/// Sampled telemetry interval, in race ticks.
pub const RACE_TELEMETRY_EVERY: u64 = 100;

/// A gate crossed during a recorded race.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckpointHit {
    /// Simulated tick at which the gate was crossed.
    pub tick: u64,
    /// Index of the gate crossed, in `foundry_mile::COURSE`.
    pub checkpoint: usize,
    /// The car's lap clock when the gate was crossed, in milliseconds.
    pub lap_ms: u64,
}

/// A speed sample from a recorded race, for target-profile comparison.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySample {
    pub tick: u64,
    pub speed: f32,
}

/// The final state of a recorded race.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RaceState {
    pub laps: u32,
    pub best_ms: u64,
    pub x: f32,
    pub y: f32,
    pub speed: f32,
}

/// A recorded Foundry Mile race: the fixed input script the drive ran on, the
/// checkpoint sequence, the finish tick, a telemetry profile and the final
/// race state.
///
/// The script is captured so a replay feeds the recorded inputs back through
/// the engine — the replay gate then checks the engine's stepping, not the
/// driver. `replay_race` on a recorded race reproduces it exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RaceRecord {
    /// Simulated milliseconds per tick.
    pub tick_ms: u64,
    /// Per-tick `[steer, throttle]` — the fixed script the drive ran on.
    pub inputs: Vec<[i8; 2]>,
    /// Every gate crossing, in order.
    pub checkpoints: Vec<CheckpointHit>,
    /// Tick at which the first lap completed, if it completed at all.
    pub finish_tick: Option<u64>,
    /// Speed samples taken every `RACE_TELEMETRY_EVERY` ticks.
    pub telemetry: Vec<TelemetrySample>,
    /// The race state when the drive ended.
    pub final_state: RaceState,
}

/// The performance targets a recorded Foundry Mile drive is held against.
///
/// The bounds are the recorded baseline rounded up with a small margin, so a
/// faithful replay always passes while a materially slower engine — or a drive
/// that degrades — trips them. [`RaceRecord::check`] compares a record against
/// the profile and reports the first target missed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TargetProfile {
    /// The most ticks the drive may take to finish the first lap.
    pub max_finish_tick: u64,
    /// The most milliseconds the best lap may take.
    pub max_best_ms: u64,
    /// The fewest gates the drive must cross — every gate of the course.
    pub min_checkpoints: usize,
}

impl TargetProfile {
    /// Check a recorded race against the profile, returning a descriptive error
    /// for the first target the drive misses.
    pub fn check(&self, record: &RaceRecord) -> Result<(), String> {
        match record.finish_tick {
            None => {
                return Err(format!(
                    "the drive never finished a lap (target: {} ticks)",
                    self.max_finish_tick
                ))
            }
            Some(tick) if tick > self.max_finish_tick => {
                return Err(format!(
                    "finish tick {tick} exceeds the target of {}",
                    self.max_finish_tick
                ))
            }
            _ => {}
        }
        if record.final_state.best_ms > self.max_best_ms {
            return Err(format!(
                "best lap {} ms exceeds the target of {} ms",
                record.final_state.best_ms, self.max_best_ms
            ));
        }
        if record.checkpoints.len() < self.min_checkpoints {
            return Err(format!(
                "the drive crossed {} gates, below the target of {}",
                record.checkpoints.len(),
                self.min_checkpoints
            ));
        }
        Ok(())
    }
}

/// The target profile the recorded Foundry Mile drive is held against.
///
/// The bounds sit just above the recorded baseline (finish tick 5669, best lap
/// 186018 ms, every gate crossed) with a margin, so a faithful replay always
/// passes while a slower engine or a degraded drive is caught.
pub const TARGET_PROFILE: TargetProfile = TargetProfile {
    max_finish_tick: 5_700,
    max_best_ms: 190_000,
    min_checkpoints: COURSE.len(),
};

/// The environment a recorded baseline was captured in, recorded alongside the
/// results so the baseline can be attributed and reproduced.
///
/// The simulation itself is deterministic and pure; this metadata is filled in
/// by the `record_race` binary, not by the library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineMeta {
    /// The fixed simulation tick rate the drive runs at, in milliseconds.
    pub tick_ms: u64,
    /// The drive's random seed, or `null`: this drive is deterministic.
    pub seed: Option<u64>,
    /// The Rust toolchain the baseline was captured with.
    pub toolchain: String,
    /// The hardware the baseline was captured on.
    pub hardware: String,
    /// A stable hash of the workspace dependency lockfile.
    pub lockfile: String,
    /// The rendering settings, or `null`: this baseline is headless.
    pub rendering: Option<String>,
}

/// A committed baseline: the environment it was captured in, plus the recorded
/// race. The replay and profile gates operate on [`Self::race`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Baseline {
    /// The environment the drive was captured in.
    pub meta: BaselineMeta,
    /// The recorded race.
    pub race: RaceRecord,
}

/// The deterministic circuit autopilot a recorded drive runs on: the same
/// control law Foundry Mile's own `full_circuit_is_drivable` test uses —
/// steer toward the next gate, cut across the inside of a corner when the
/// approach changes direction, and lift off above 8 m/s. Deterministic in car
/// state, so the same drive always produces the same script.
#[derive(Default)]
struct Autopilot {
    corner: Option<usize>,
}

impl Autopilot {
    fn input(&mut self, car: &Car) -> [i8; 2] {
        let (mut target, dir) = COURSE[car.next];
        let (prev, approach) = COURSE[(car.next + 15) % COURSE.len()];
        if approach != dir && self.corner != Some(car.next) {
            let cross = prev + approach * 48.;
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
        [steer, throttle]
    }
}

/// Collected while stepping a recorded drive.
#[derive(Default)]
struct Outcome {
    checkpoints: Vec<CheckpointHit>,
    telemetry: Vec<TelemetrySample>,
    finish_tick: Option<u64>,
}

/// Step the engine one tick and collect the drive's checkpoints and telemetry.
fn step(car: &mut Car, input: &[i8; 2], tick_ms: u64, tick: u64, outcome: &mut Outcome) {
    let gate = car.next;
    car.update(
        &Input {
            steer: input[0],
            throttle: input[1],
            ..Default::default()
        },
        tick_ms,
        tick * tick_ms,
    );
    if car.next != gate {
        outcome.checkpoints.push(CheckpointHit {
            tick,
            checkpoint: gate,
            lap_ms: car.lap_ms,
        });
    }
    if tick.is_multiple_of(RACE_TELEMETRY_EVERY) {
        outcome.telemetry.push(TelemetrySample {
            tick,
            speed: car.speed,
        });
    }
    if car.laps > 0 && outcome.finish_tick.is_none() {
        outcome.finish_tick = Some(tick);
    }
}

/// The final race state of a car.
fn final_state(car: &Car) -> RaceState {
    let position = car.position();
    RaceState {
        laps: car.laps,
        best_ms: car.best,
        x: position.x,
        y: position.y,
        speed: car.speed,
    }
}

/// Record a Foundry Mile race: the autopilot drives the circuit at a fixed
/// tick rate until the first lap completes (or `max_ticks` is reached), and
/// the fixed input script, checkpoint sequence, telemetry profile and final
/// race state are captured.
pub fn record_race(tick_ms: u64, max_ticks: u64) -> RaceRecord {
    let mut car = Car::new(1);
    let mut autopilot = Autopilot::default();
    let mut inputs = Vec::new();
    let mut outcome = Outcome::default();
    for tick in 1..=max_ticks {
        let input = autopilot.input(&car);
        inputs.push(input);
        step(&mut car, &input, tick_ms, tick, &mut outcome);
        if outcome.finish_tick.is_some() {
            break;
        }
    }
    RaceRecord {
        tick_ms,
        inputs,
        checkpoints: outcome.checkpoints,
        finish_tick: outcome.finish_tick,
        telemetry: outcome.telemetry,
        final_state: final_state(&car),
    }
}

/// Replay a recorded race by feeding its fixed input script back through the
/// engine. A faithful replay reproduces the recorded record exactly.
pub fn replay_race(recorded: &RaceRecord) -> RaceRecord {
    let mut car = Car::new(1);
    let mut outcome = Outcome::default();
    for (index, input) in recorded.inputs.iter().enumerate() {
        step(
            &mut car,
            input,
            recorded.tick_ms,
            index as u64 + 1,
            &mut outcome,
        );
        if outcome.finish_tick.is_some() {
            break;
        }
    }
    RaceRecord {
        tick_ms: recorded.tick_ms,
        inputs: recorded.inputs.clone(),
        checkpoints: outcome.checkpoints,
        finish_tick: outcome.finish_tick,
        telemetry: outcome.telemetry,
        final_state: final_state(&car),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traffic_capture_is_reproducible() {
        let players = vec![Car::new(0)];
        let first = capture_traffic(12_345, &players);
        let second = capture_traffic(12_345, &players);
        assert_eq!(first, second, "sampling the same snapshot twice must agree");
        assert!(
            !first.poses.is_empty(),
            "the workload should contain traffic"
        );
    }

    #[test]
    fn traffic_advances_with_the_clock() {
        let players = vec![Car::new(0)];
        let early = capture_traffic(0, &players);
        let later = capture_traffic(5_000, &players);
        assert_ne!(early, later, "traffic is time-stepped, not static");
    }

    #[test]
    fn drive_replay_reproduces_the_sequence() {
        let players = vec![Car::new(0)];
        let recorded = capture_drive(0, 1_000, 12, &players);
        let replayed = capture_drive(0, 1_000, 12, &players);
        assert_eq!(
            recorded, replayed,
            "a replayed drive must match pose-for-pose"
        );
        assert_eq!(recorded.samples.len(), 12, "every tick is captured");
        let times: Vec<u64> = recorded.samples.iter().map(|s| s.time_ms).collect();
        assert_eq!(
            times.first(),
            Some(&0),
            "the drive starts at the recorded start"
        );
        assert!(
            times.windows(2).all(|w| w[1] > w[0]),
            "the clock advances monotonically"
        );
    }

    #[test]
    fn race_replay_reproduces_the_sequence() {
        let recorded = record_race(RACE_TICK_MS, 7_000);
        assert_eq!(
            recorded,
            record_race(RACE_TICK_MS, 7_000),
            "the same drive records identically"
        );
        let replayed = replay_race(&recorded);
        assert_eq!(
            replayed, recorded,
            "replaying the fixed script reproduces the record"
        );

        let finish = recorded
            .finish_tick
            .expect("the autopilot completes the lap");
        assert_eq!(
            recorded.final_state.laps, 1,
            "the recorded drive completes one lap"
        );
        assert!(recorded.final_state.best_ms > 0, "the lap time is recorded");
        assert!(
            recorded.checkpoints.len() >= COURSE.len(),
            "every gate is crossed"
        );
        let ticks: Vec<u64> = recorded.checkpoints.iter().map(|c| c.tick).collect();
        assert!(
            ticks.windows(2).all(|w| w[1] > w[0]),
            "checkpoints advance with the clock"
        );
        assert_eq!(
            ticks.last(),
            Some(&finish),
            "the last checkpoint is the finish"
        );
        assert!(
            !recorded.telemetry.is_empty(),
            "the drive leaves a telemetry profile"
        );
    }

    /// Load the committed baseline fixture.
    fn load_baseline() -> Baseline {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/race.json");
        serde_json::from_slice(&std::fs::read(&path).expect("the fixture is committed"))
            .expect("the fixture parses")
    }

    #[test]
    fn recorded_race_fixture_replays() {
        let baseline = load_baseline();
        assert_eq!(
            replay_race(&baseline.race),
            baseline.race,
            "the committed fixture replays on this revision"
        );
    }

    #[test]
    fn recorded_race_meets_the_target_profile() {
        let record = record_race(RACE_TICK_MS, 7_000);
        TARGET_PROFILE
            .check(&record)
            .unwrap_or_else(|error| panic!("a recorded race misses the profile: {error}"));
        TARGET_PROFILE
            .check(&load_baseline().race)
            .unwrap_or_else(|error| panic!("the committed fixture misses the profile: {error}"));
    }

    #[test]
    fn committed_baseline_records_its_environment() {
        let baseline = load_baseline();
        assert_eq!(
            baseline.meta.tick_ms, RACE_TICK_MS,
            "the tick rate is recorded"
        );
        assert!(
            !baseline.meta.toolchain.is_empty(),
            "the toolchain is recorded"
        );
        assert!(
            !baseline.meta.hardware.is_empty(),
            "the hardware is recorded"
        );
        assert!(
            baseline.meta.lockfile.starts_with("fnv1a64:"),
            "the lockfile hash is recorded: {}",
            baseline.meta.lockfile
        );
        assert_eq!(
            baseline.meta.seed, None,
            "the deterministic drive records no seed"
        );
        assert_eq!(
            baseline.meta.rendering, None,
            "the headless drive records no rendering"
        );
    }
}
