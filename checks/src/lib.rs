//! Arcana cross-checks.
//!
//! This crate captures reproducible Foundry Mile workloads — the reference
//! traffic the engine is benchmarked and replayed against, plus a recorded
//! race drive with its fixed input script, checkpoint sequence and final race
//! state. Foundry Mile stays in its own repository; the workloads reference a
//! recorded revision rather than copying the game in, so a baseline run can be
//! reproduced exactly.
//!
//! The headless record covers simulated time and race state. Frame times and
//! peak memory belong to a desktop app run, so this crate defines the
//! [`FrameProfile`] recording type and [`FrameRecorder`] that an app run
//! populates, together with the gates that inspect them.
//!
//! The gates cover the Phase 1 boxes: [`hitch_gate`] trips on a frame-time
//! stall, [`inactive_world_check`] trips on an injected full-world scan,
//! [`split_phases`] and [`replay_phases`] replay a drive one checkpoint at a
//! time, and [`redundant_write_check`] and [`stale_vehicle_check`] catch
//! sloppy world recording over a [`record_moving_to_idle`] drive even when
//! frame times pass.
//!
//! Streaming is not yet an engine feature, so box 617 lands as a checks-level
//! fixture and gate: [`StreamingRecord`] models a scene whose required assets
//! stream in over ticks, [`streaming_replay_gate`] fails an incomplete but
//! faster scene and passes a complete-and-faithful one, and the streaming
//! contracts (stationary dispatch, oversubscribed preparation, competing
//! uploads, delayed shaders) each carry a deterministic fixture. See the
//! `streaming` module.

use foundry_mile::{traffic, Car, Input, COURSE};
use serde::{Deserialize, Serialize};

mod streaming;

pub use streaming::*;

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
    /// Full-world scans performed during the run. The headless simulation
    /// scans only the active region, so this stays zero; an app run that
    /// re-scans the whole world increments it, tripping
    /// [`inactive_world_check`]. Defaults to zero so older fixtures parse.
    #[serde(default)]
    pub full_world_scans: u32,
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
    /// The frame-time and memory profile recorded alongside the race by a
    /// release/desktop run, or `null` for a headless baseline that rendered no
    /// frames. A desktop run populates this through [`FrameRecorder`].
    #[serde(default)]
    pub frame_profile: Option<FrameProfile>,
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
        full_world_scans: 0,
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
        full_world_scans: recorded.full_world_scans,
    }
}

/// A gate a recording can fail, with the detail needed to report it.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CheckError {
    /// A recorded frame took longer than the hitch gate allows.
    #[error(
        "frame time {worst_frame_time_ms:.2} ms exceeds the hitch gate of {threshold_ms:.2} ms"
    )]
    FrameHitch {
        /// The worst (maximum) frame time observed, in milliseconds.
        worst_frame_time_ms: f32,
        /// The hitch gate threshold, in milliseconds.
        threshold_ms: f32,
    },
    /// A full-world scan was recorded even though the world was inactive.
    #[error("{count} full-world scan(s) recorded against an inactive world")]
    FullWorldScan {
        /// The number of full-world scans the record flags.
        count: u32,
    },
    /// The recorder wrote world state that had not changed.
    #[error("{count} redundant write(s): world state was written without changing")]
    RedundantWrites {
        /// The number of writes that changed nothing.
        count: usize,
    },
    /// A returning vehicle was reported with data that had gone stale.
    #[error("{count} stale vehicle report(s): data lagged the current tick")]
    StaleVehicles {
        /// The number of vehicle reports whose data lagged the current tick.
        count: usize,
    },
}

/// A release/desktop run's frame-time and memory profile.
///
/// Recorded alongside a [`RaceRecord`] by an app run: the headless simulation
/// records no frame times, so this type lives in `arcana-checks` for the app
/// to populate through a [`FrameRecorder`], and the gates here inspect it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameProfile {
    /// Per-frame wall-clock time samples in milliseconds, in capture order.
    pub frame_times_ms: Vec<f32>,
    /// Peak process memory observed during the run, in bytes.
    pub peak_memory_bytes: u64,
}

impl FrameProfile {
    /// The number of recorded frame-time samples.
    pub fn frame_count(&self) -> usize {
        self.frame_times_ms.len()
    }

    /// The mean frame time in milliseconds, or `None` if nothing was recorded.
    pub fn mean_frame_time_ms(&self) -> Option<f32> {
        if self.frame_times_ms.is_empty() {
            None
        } else {
            let total: f32 = self.frame_times_ms.iter().sum();
            Some(total / self.frame_times_ms.len() as f32)
        }
    }

    /// The worst (maximum) frame time in milliseconds, or `None` if nothing was
    /// recorded.
    pub fn max_frame_time_ms(&self) -> Option<f32> {
        self.frame_times_ms
            .iter()
            .fold(None, |acc: Option<f32>, &t| {
                Some(acc.map_or(t, |peak| peak.max(t)))
            })
    }
}

/// Accumulates frame-time and memory samples during a run and seals them into
/// a [`FrameProfile`].
///
/// An app run calls [`FrameRecorder::sample_frame`] once per rendered frame
/// and [`FrameRecorder::note_memory`] whenever it observes process memory,
/// then [`FrameRecorder::finish`] seals the recording. Samples that are not
/// finite or negative are ignored, so a stalled or mis-measured frame cannot
/// poison the profile.
#[derive(Debug, Default)]
pub struct FrameRecorder {
    frame_times_ms: Vec<f32>,
    peak_memory_bytes: u64,
}

impl FrameRecorder {
    /// Start a new, empty recording.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one frame's wall-clock time in milliseconds. Non-finite or
    /// negative samples are ignored.
    pub fn sample_frame(&mut self, frame_time_ms: f32) {
        if frame_time_ms.is_finite() && frame_time_ms >= 0.0 {
            self.frame_times_ms.push(frame_time_ms);
        }
    }

    /// Note the process memory observed this frame, keeping the running peak.
    pub fn note_memory(&mut self, bytes: u64) {
        if bytes > self.peak_memory_bytes {
            self.peak_memory_bytes = bytes;
        }
    }

    /// Seal the recording into a [`FrameProfile`].
    pub fn finish(self) -> FrameProfile {
        FrameProfile {
            frame_times_ms: self.frame_times_ms,
            peak_memory_bytes: self.peak_memory_bytes,
        }
    }
}

/// The frame-time hitch gate.
///
/// Passes when no recorded frame exceeds `threshold_ms`; fails with the worst
/// frame time when an intentional stall trips it. An empty profile records no
/// frames and so has no hitches to report.
pub fn hitch_gate(profile: &FrameProfile, threshold_ms: f32) -> Result<(), CheckError> {
    match profile.max_frame_time_ms() {
        Some(worst) if worst > threshold_ms => Err(CheckError::FrameHitch {
            worst_frame_time_ms: worst,
            threshold_ms,
        }),
        _ => Ok(()),
    }
}

/// The inactive-world check.
///
/// The workload's world is static between changes, so a full-world scan is
/// unnecessary while nothing moves. Passes for a record that scans only the
/// active region; fails when the record flags at least one full-world scan —
/// an injected scan the inactive world did not need.
pub fn inactive_world_check(record: &RaceRecord) -> Result<(), CheckError> {
    if record.full_world_scans > 0 {
        Err(CheckError::FullWorldScan {
            count: record.full_world_scans,
        })
    } else {
        Ok(())
    }
}

/// The first simulated tick of a recorded race. The recorder numbers ticks
/// from one, so phases are delimited against this base.
pub const RACE_FIRST_TICK: u64 = 1;

/// One phase of a recorded race, delimited by the checkpoint that ends it.
///
/// Phases split a replay into per-checkpoint segments so each segment can be
/// replayed and checked on its own. Ticks follow the recorder's convention
/// (see [`RACE_FIRST_TICK`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RacePhase {
    /// Index of the checkpoint gate that ends this phase.
    pub checkpoint: usize,
    /// The first tick of the phase, inclusive.
    pub start_tick: u64,
    /// The tick the phase's checkpoint is crossed, inclusive.
    pub end_tick: u64,
}

/// Split a recorded race into per-checkpoint phases.
///
/// Each phase runs from just after the previous checkpoint — or from the start
/// of the race — through the tick its own checkpoint is crossed. The phases
/// tile the recorded drive exactly, so replaying them re-covers the whole race.
pub fn split_phases(record: &RaceRecord) -> Vec<RacePhase> {
    let mut phases = Vec::with_capacity(record.checkpoints.len());
    let mut start = RACE_FIRST_TICK;
    for checkpoint in &record.checkpoints {
        phases.push(RacePhase {
            checkpoint: checkpoint.checkpoint,
            start_tick: start,
            end_tick: checkpoint.tick,
        });
        start = checkpoint.tick + 1;
    }
    phases
}

/// The outcome of replaying one phase of a recorded race.
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseReplay {
    /// Index of the phase this result describes.
    pub phase: usize,
    /// Whether the replay reproduced this phase's checkpoint at the recorded
    /// tick.
    pub reproduced: bool,
}

/// Replay a recorded race phase by phase.
///
/// The race is replayed once — engine state carries across phase boundaries,
/// since a phase is a segment of the same drive — and each phase is checked
/// against its recorded checkpoint: a phase reproduces when the replay crosses
/// that gate at the recorded tick. Returns one [`PhaseReplay`] per phase from
/// [`split_phases`]; a phase never reached, or crossed at a different tick, is
/// reported as not reproduced.
pub fn replay_phases(record: &RaceRecord) -> Vec<PhaseReplay> {
    let phases = split_phases(record);
    let mut reproduced = vec![false; phases.len()];
    let mut car = Car::new(1);
    let mut next = 0usize;
    for (index, input) in record.inputs.iter().enumerate() {
        let tick = index as u64 + RACE_FIRST_TICK;
        let gate = car.next;
        car.update(
            &Input {
                steer: input[0],
                throttle: input[1],
                ..Default::default()
            },
            record.tick_ms,
            tick * record.tick_ms,
        );
        if car.next != gate && next < phases.len() {
            let phase = &phases[next];
            if gate == phase.checkpoint && tick == phase.end_tick {
                reproduced[next] = true;
            }
            next += 1;
        }
        if car.laps > 0 {
            break;
        }
    }
    phases
        .iter()
        .enumerate()
        .map(|(phase, _)| PhaseReplay {
            phase,
            reproduced: reproduced[phase],
        })
        .collect()
}

/// Speed change, in metres per second, below which a tick's world state counts
/// as unchanged. Used to decide when a write is redundant and when a vehicle
/// report goes stale on a static world.
pub const STATIC_SPEED_EPSILON: f32 = 1e-3;

/// One tick of a recorded drive's world state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldTick {
    /// Monotonic tick index.
    pub tick: u64,
    /// The car's speed in metres per second.
    pub speed: f32,
    /// Whether the engine emitted a world-state write this tick.
    pub wrote: bool,
    /// The tick at which this sample's data was last fresh. Equals `tick` for
    /// freshly computed data; lags `tick` while the world is static and the
    /// writer re-emits stale data.
    pub stamp: u64,
}

/// A recorded drive's per-tick world state, used by the recording-quality
/// checks. Produced by [`record_moving_to_idle`] for the moving-to-idle
/// fixture, or synthesized by a test.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldRecording {
    /// Simulated milliseconds per tick.
    pub tick_ms: u64,
    /// The per-tick world state, in tick order.
    pub ticks: Vec<WorldTick>,
    /// The world state when the drive ended.
    pub final_state: RaceState,
}

/// Record a moving-to-idle drive: the car accelerates for `moving_ticks`, then
/// lifts off and coasts to rest over `idle_ticks`. Each tick's speed is
/// captured; the recorder writes every tick (a naive writer), and stamps each
/// sample with the tick its data was last fresh — so the static tail carries a
/// stale stamp, which is exactly what [`redundant_write_check`] and
/// [`stale_vehicle_check`] catch.
pub fn record_moving_to_idle(tick_ms: u64, moving_ticks: u64, idle_ticks: u64) -> WorldRecording {
    let mut car = Car::new(1);
    let total = moving_ticks + idle_ticks;
    let mut ticks = Vec::with_capacity(total as usize);
    let mut last_speed: Option<f32> = None;
    let mut last_fresh_stamp = RACE_FIRST_TICK;
    for tick in RACE_FIRST_TICK..=total {
        let throttle = if tick <= moving_ticks { 1 } else { 0 };
        car.update(
            &Input {
                steer: 0,
                throttle,
                ..Default::default()
            },
            tick_ms,
            tick * tick_ms,
        );
        let speed = car.speed;
        let changed = match last_speed {
            None => true,
            Some(prev) => (speed - prev).abs() > STATIC_SPEED_EPSILON,
        };
        if changed {
            last_fresh_stamp = tick;
        }
        ticks.push(WorldTick {
            tick,
            speed,
            wrote: true,
            stamp: last_fresh_stamp,
        });
        last_speed = Some(speed);
    }
    WorldRecording {
        tick_ms,
        ticks,
        final_state: final_state(&car),
    }
}

/// The redundant-write check.
///
/// A write is redundant when the engine emits world state that did not change
/// from the previous tick. Passes when every write moved the world; fails with
/// the count of no-op writes when the recorder keeps writing a static world.
pub fn redundant_write_check(recording: &WorldRecording) -> Result<(), CheckError> {
    let mut redundant = 0usize;
    for pair in recording.ticks.windows(2) {
        let (prev, cur) = (&pair[0], &pair[1]);
        if cur.wrote && (cur.speed - prev.speed).abs() <= STATIC_SPEED_EPSILON {
            redundant += 1;
        }
    }
    if redundant > 0 {
        Err(CheckError::RedundantWrites { count: redundant })
    } else {
        Ok(())
    }
}

/// The stale returning-vehicle check.
///
/// A vehicle report is stale when its freshness stamp lags the current tick by
/// more than `max_stale_ticks` — the writer re-emitted a vehicle's data while
/// the world was static instead of refreshing it. Passes when every report is
/// fresh; fails with the count of stale reports otherwise.
pub fn stale_vehicle_check(
    recording: &WorldRecording,
    max_stale_ticks: u64,
) -> Result<(), CheckError> {
    let mut stale = 0usize;
    for tick in &recording.ticks {
        if tick.stamp + max_stale_ticks < tick.tick {
            stale += 1;
        }
    }
    if stale > 0 {
        Err(CheckError::StaleVehicles { count: stale })
    } else {
        Ok(())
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

    #[test]
    fn frame_profile_records_and_replays() {
        let mut recorder = FrameRecorder::new();
        for ms in [16.0_f32, 16.5, 17.0, 33.0] {
            recorder.sample_frame(ms);
        }
        recorder.note_memory(64 * 1024 * 1024);
        recorder.note_memory(128 * 1024 * 1024);
        recorder.note_memory(96 * 1024 * 1024);
        let profile = recorder.finish();

        assert_eq!(profile.frame_count(), 4, "every frame is recorded");
        assert_eq!(
            profile.peak_memory_bytes,
            128 * 1024 * 1024,
            "the running peak memory is kept"
        );

        // The profile survives a serde round-trip — an app persists it
        // alongside the race record.
        let json = serde_json::to_vec(&profile).expect("the profile serializes");
        let restored: FrameProfile = serde_json::from_slice(&json).expect("the profile parses");
        assert_eq!(restored, profile, "the profile round-trips through JSON");
        assert_eq!(
            restored.frame_times_ms, profile.frame_times_ms,
            "frame times are preserved"
        );
    }

    #[test]
    fn frame_profile_ignores_bad_samples() {
        let mut recorder = FrameRecorder::new();
        recorder.sample_frame(f32::NAN);
        recorder.sample_frame(f32::INFINITY);
        recorder.sample_frame(-5.0);
        recorder.sample_frame(16.0);
        let profile = recorder.finish();
        assert_eq!(
            profile.frame_times_ms,
            vec![16.0],
            "only finite, non-negative samples are kept"
        );
    }

    #[test]
    fn frame_profile_summaries() {
        let profile = FrameProfile {
            frame_times_ms: vec![10.0, 20.0, 30.0],
            peak_memory_bytes: 0,
        };
        assert_eq!(profile.mean_frame_time_ms(), Some(20.0));
        assert_eq!(profile.max_frame_time_ms(), Some(30.0));

        let empty = FrameProfile {
            frame_times_ms: vec![],
            peak_memory_bytes: 0,
        };
        assert_eq!(
            empty.mean_frame_time_ms(),
            None,
            "an empty profile has no mean"
        );
        assert_eq!(
            empty.max_frame_time_ms(),
            None,
            "an empty profile has no max"
        );
    }

    #[test]
    fn hitch_gate_trips_on_a_stall() {
        // A clean run never exceeds the gate.
        let clean = FrameProfile {
            frame_times_ms: vec![16.0; 10],
            peak_memory_bytes: 0,
        };
        hitch_gate(&clean, 33.0).expect("a clean run has no hitches");

        // An intentional stall trips the gate and reports the worst frame.
        let mut recorder = FrameRecorder::new();
        for _ in 0..10 {
            recorder.sample_frame(16.0);
        }
        recorder.sample_frame(120.0);
        let stalled = recorder.finish();
        let error =
            hitch_gate(&stalled, 33.0).expect_err("the injected stall trips the hitch gate");
        match error {
            CheckError::FrameHitch {
                worst_frame_time_ms,
                threshold_ms,
            } => {
                assert_eq!(worst_frame_time_ms, 120.0);
                assert_eq!(threshold_ms, 33.0);
            }
            other => panic!("expected a frame hitch, got {other:?}"),
        }
    }

    #[test]
    fn inactive_world_check_trips_on_a_full_scan() {
        // The committed baseline scans only the active region.
        let record = load_baseline().race;
        assert_eq!(
            record.full_world_scans, 0,
            "the headless run does no full-world scan"
        );
        inactive_world_check(&record).expect("an inactive world needs no full-world scan");

        // An injected full-world scan trips the check.
        let mut scanned = record.clone();
        scanned.full_world_scans = 1;
        let error = inactive_world_check(&scanned).expect_err("an injected scan trips the check");
        assert!(matches!(error, CheckError::FullWorldScan { count: 1 }));
    }

    #[test]
    fn replay_phases_tile_and_reproduce_a_faithful_drive() {
        let record = load_baseline().race;
        let phases = split_phases(&record);

        // One phase per checkpoint, contiguous, starting at the first tick.
        assert_eq!(phases.len(), record.checkpoints.len());
        assert_eq!(
            phases
                .first()
                .expect("there is at least one phase")
                .start_tick,
            RACE_FIRST_TICK
        );
        assert!(
            phases
                .windows(2)
                .all(|w| w[1].start_tick == w[0].end_tick + 1),
            "phases are contiguous"
        );
        assert!(
            phases.iter().all(|p| p.end_tick >= p.start_tick),
            "every phase has a non-empty span"
        );

        // A faithful drive replays every phase.
        let results = replay_phases(&record);
        assert_eq!(results.len(), phases.len());
        assert!(
            results.iter().all(|r| r.reproduced),
            "a faithful drive reproduces every phase: {results:?}"
        );
    }

    #[test]
    fn replay_phases_catch_a_corrupted_checkpoint() {
        let mut record = load_baseline().race;
        // Corrupt one checkpoint's tick so the replay no longer meets it.
        let target = 5;
        record.checkpoints[target].tick += 1;

        let results = replay_phases(&record);
        assert_eq!(results.len(), record.checkpoints.len());
        let missed: Vec<usize> = results
            .iter()
            .filter(|r| !r.reproduced)
            .map(|r| r.phase)
            .collect();
        assert_eq!(
            missed,
            vec![target],
            "only the corrupted checkpoint's phase is missed"
        );
    }

    #[test]
    fn moving_to_idle_fixture_is_recorded() {
        let tick_ms = 33u64;
        let moving = 60u64;
        let idle = 700u64;
        let recording = record_moving_to_idle(tick_ms, moving, idle);

        // One sample per tick, ticks monotonic from the first tick.
        assert_eq!(recording.ticks.len(), (moving + idle) as usize);
        let ticks: Vec<u64> = recording.ticks.iter().map(|t| t.tick).collect();
        assert_eq!(ticks.first(), Some(&RACE_FIRST_TICK));
        assert!(ticks.windows(2).all(|w| w[1] > w[0]), "ticks advance");

        // The car moves: it reaches speed during the moving phase.
        let peak = recording
            .ticks
            .iter()
            .map(|t| t.speed)
            .fold(0.0_f32, f32::max);
        assert!(peak > 5.0, "the car accelerates: peak {peak}");

        // Then it goes idle: the final speed is at rest.
        let final_speed = recording.ticks.last().expect("there are ticks").speed;
        assert!(
            final_speed.abs() < STATIC_SPEED_EPSILON,
            "the car comes to rest: {final_speed}"
        );
    }

    #[test]
    fn redundant_write_check_catches_a_static_writer() {
        let recording = record_moving_to_idle(33, 60, 700);

        // The naive writer emits a write every tick, so the static tail is
        // full of redundant writes.
        let error = redundant_write_check(&recording)
            .expect_err("a writer that never stops writing trips the check");
        match error {
            CheckError::RedundantWrites { count } => {
                assert!(count > 0, "the static tail produces redundant writes");
            }
            other => panic!("expected redundant writes, got {other:?}"),
        }

        // A recorder that only writes when the world changes passes.
        let speeds: Vec<f32> = recording.ticks.iter().map(|t| t.speed).collect();
        let mut clean = recording.clone();
        let cleaned = recording
            .ticks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let changed = i == 0 || (t.speed - speeds[i - 1]).abs() > STATIC_SPEED_EPSILON;
                WorldTick {
                    wrote: changed,
                    ..t.clone()
                }
            })
            .collect();
        clean.ticks = cleaned;
        redundant_write_check(&clean).expect("a change-only writer has no redundant writes");
    }

    #[test]
    fn stale_vehicle_check_catches_a_stale_writer() {
        let recording = record_moving_to_idle(33, 60, 700);

        // The static tail re-emits vehicle data with a stamp that lags the
        // current tick.
        let error = stale_vehicle_check(&recording, 10)
            .expect_err("a stale returning vehicle trips the check");
        match error {
            CheckError::StaleVehicles { count } => {
                assert!(count > 0, "the static tail produces stale reports");
            }
            other => panic!("expected stale vehicles, got {other:?}"),
        }

        // A writer that always stamps fresh passes.
        let fresh = WorldRecording {
            tick_ms: recording.tick_ms,
            ticks: recording
                .ticks
                .iter()
                .map(|t| WorldTick {
                    stamp: t.tick,
                    ..t.clone()
                })
                .collect(),
            final_state: recording.final_state.clone(),
        };
        stale_vehicle_check(&fresh, 10).expect("a fresh writer has no stale reports");
    }
}
