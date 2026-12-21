//! Arcana cross-checks.
//!
//! This crate captures a reproducible Foundry Mile workload — the reference
//! traffic the engine is benchmarked and replayed against. Foundry Mile stays
//! in its own repository; the workload references a recorded revision rather
//! than copying the game in, so a baseline run can be reproduced exactly.

use foundry_mile::{traffic, Car};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traffic_capture_is_reproducible() {
        let players = vec![Car::new(0)];
        let first = capture_traffic(12_345, &players);
        let second = capture_traffic(12_345, &players);
        assert_eq!(first, second, "sampling the same snapshot twice must agree");
        assert!(!first.poses.is_empty(), "the workload should contain traffic");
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
        assert_eq!(recorded, replayed, "a replayed drive must match pose-for-pose");
        assert_eq!(recorded.samples.len(), 12, "every tick is captured");
        let times: Vec<u64> = recorded.samples.iter().map(|s| s.time_ms).collect();
        assert_eq!(times.first(), Some(&0), "the drive starts at the recorded start");
        assert!(times.windows(2).all(|w| w[1] > w[0]), "the clock advances monotonically");
    }
}