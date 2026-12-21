//! Performance fixtures and profiles for generated games.
//!
//! Phase 3 asks to *test generated games with performance fixtures and a
//! profile*, and to *show before/after results, missing measurements and failed
//! gates in Studio alongside proposed changes*.
//!
//! This module is the Bevy-free logic core for that:
//!
//! * [`PerformanceProfile`] — target thresholds (metric → maximum acceptable
//!   value) a generated game must meet.
//! * [`PerformanceFixture`] — a named scenario paired with the profile it is
//!   measured against.
//! * [`BeforeAfter`] — run a fixture against measurements taken **before** and
//!   **after** a change; [`evaluate`](BeforeAfter::evaluate) produces the
//!   [`PerfResult`].
//! * [`PerfResult`] — gate results before and after, the gates passing after
//!   the change, and the thresholds with **no measurement** (missing).
//! * [`Gate`] — one threshold compared against an actual measurement.
//! * [`ProfileReport`] — what Studio shows alongside a proposed change: the
//!   before/after results, the missing measurements and the failed gates.
//!
//! Everything here is deterministic arithmetic: a gate passes when its measured
//! value is within the threshold, and a threshold with no measurement is
//! reported missing rather than silently passed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Measured metric values: metric name → value.
pub type Measurements = BTreeMap<String, f64>;

/// A target threshold for one measured metric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Threshold {
    /// The metric this threshold applies to, e.g. `frame_time_ms`.
    pub metric: String,
    /// The maximum acceptable value, inclusive.
    pub max: f64,
}

/// A performance profile: the target thresholds a generated game must meet.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PerformanceProfile {
    /// The profile's name, e.g. `60-fps`.
    pub name: String,
    /// The target thresholds.
    pub thresholds: Vec<Threshold>,
}

impl PerformanceProfile {
    /// A named profile with no thresholds.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            thresholds: Vec::new(),
        }
    }

    /// Add a target threshold, consuming and returning the profile.
    #[must_use]
    pub fn with_threshold(mut self, metric: impl Into<String>, max: f64) -> Self {
        self.thresholds.push(Threshold {
            metric: metric.into(),
            max,
        });
        self
    }
}

/// A performance fixture: a named scenario plus the profile it must meet.
#[derive(Debug, Clone, PartialEq)]
pub struct PerformanceFixture {
    /// The scenario's name, e.g. `city-cruise`.
    pub name: String,
    /// The profile the scenario is measured against.
    pub profile: PerformanceProfile,
}

impl PerformanceFixture {
    /// A fixture pairing `name` with `profile`.
    #[must_use]
    pub fn new(name: impl Into<String>, profile: PerformanceProfile) -> Self {
        Self {
            name: name.into(),
            profile,
        }
    }
}

/// One gate: a profile threshold compared against an actual measurement.
///
/// A gate passes when `actual` is within `threshold` (inclusive).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    /// The metric the gate measures, e.g. `frame_time_ms`.
    pub name: String,
    /// The maximum acceptable value (inclusive).
    pub threshold: f64,
    /// The measured value.
    pub actual: f64,
    /// Whether `actual` is within `threshold`.
    pub passed: bool,
}

/// The outcome of running a fixture before and after a change.
///
/// `before` and `after` hold the gate results measured before and after the
/// change; `passed_gates` and `missing_measurements` describe the **after**
/// run, which is what Studio shows alongside the proposed change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerfResult {
    /// The fixture this result is for.
    pub fixture: String,
    /// Gate results measured **before** the change.
    pub before: Vec<Gate>,
    /// Gate results measured **after** the change.
    pub after: Vec<Gate>,
    /// Gates passing **after** the change.
    pub passed_gates: Vec<Gate>,
    /// Thresholds with no measurement after the change.
    pub missing_measurements: Vec<String>,
}

impl PerfResult {
    /// Gates failing after the change.
    #[must_use]
    pub fn failed_gates(&self) -> Vec<&Gate> {
        self.after.iter().filter(|gate| !gate.passed).collect()
    }

    /// Whether the after run passes every gate and measures everything.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.missing_measurements.is_empty() && self.after.iter().all(|gate| gate.passed)
    }
}

/// A before/after performance run of one fixture.
///
/// Run the fixture against measurements taken **before** and **after** a
/// change; [`evaluate`](Self::evaluate) produces the [`PerfResult`] Studio
/// shows alongside the proposed change.
#[derive(Debug, Clone, PartialEq)]
pub struct BeforeAfter {
    /// The fixture being run.
    pub fixture: PerformanceFixture,
    /// Measurements taken before the change.
    pub before: Measurements,
    /// Measurements taken after the change.
    pub after: Measurements,
}

impl BeforeAfter {
    /// A before/after run of `fixture`.
    #[must_use]
    pub fn new(fixture: PerformanceFixture, before: &Measurements, after: &Measurements) -> Self {
        Self {
            fixture,
            before: before.clone(),
            after: after.clone(),
        }
    }

    /// Evaluate the run: gate results, passed gates and missing measurements.
    ///
    /// Every profile threshold becomes a gate when the metric is measured;
    /// thresholds with no measurement are reported missing instead (for both
    /// the before and after runs, though only the after run's missing
    /// measurements are surfaced in [`PerfResult`]).
    #[must_use]
    pub fn evaluate(&self) -> PerfResult {
        let (before_gates, _) = Self::gates_for(&self.fixture.profile, &self.before);
        let (after_gates, missing) = Self::gates_for(&self.fixture.profile, &self.after);
        let passed_gates = after_gates
            .iter()
            .filter(|gate| gate.passed)
            .cloned()
            .collect();
        PerfResult {
            fixture: self.fixture.name.clone(),
            before: before_gates,
            after: after_gates,
            passed_gates,
            missing_measurements: missing,
        }
    }

    /// Evaluate gates for `measurements`: every threshold with a measurement
    /// becomes a gate; thresholds without one are reported missing.
    fn gates_for(
        profile: &PerformanceProfile,
        measurements: &Measurements,
    ) -> (Vec<Gate>, Vec<String>) {
        let mut gates = Vec::new();
        let mut missing = Vec::new();
        for threshold in &profile.thresholds {
            match measurements.get(&threshold.metric) {
                Some(actual) => gates.push(Gate {
                    name: threshold.metric.clone(),
                    threshold: threshold.max,
                    actual: *actual,
                    passed: *actual <= threshold.max,
                }),
                None => missing.push(threshold.metric.clone()),
            }
        }
        (gates, missing)
    }
}

/// What Studio shows alongside a proposed change: before/after results, missing
/// measurements and failed gates across fixtures.
#[derive(Debug, Clone, Default)]
pub struct ProfileReport {
    results: Vec<PerfResult>,
}

impl ProfileReport {
    /// An empty report.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a fixture's before/after result.
    pub fn add(&mut self, result: PerfResult) {
        self.results.push(result);
    }

    /// Every fixture result, in report order.
    #[must_use]
    pub fn results(&self) -> &[PerfResult] {
        &self.results
    }

    /// Missing measurements across all fixtures, sorted and deduplicated.
    #[must_use]
    pub fn missing_measurements(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .results
            .iter()
            .flat_map(|result| result.missing_measurements.clone())
            .collect();
        all.sort();
        all.dedup();
        all
    }

    /// Failed gates across all fixtures, each paired with its fixture name.
    #[must_use]
    pub fn failed_gates(&self) -> Vec<(&str, &Gate)> {
        self.results
            .iter()
            .flat_map(|result| {
                result
                    .failed_gates()
                    .into_iter()
                    .map(move |gate| (result.fixture.as_str(), gate))
            })
            .collect()
    }

    /// Whether every fixture passes after the change with nothing missing.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        !self.results.is_empty() && self.results.iter().all(PerfResult::all_passed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile with one frame-time threshold.
    fn profile() -> PerformanceProfile {
        PerformanceProfile::new("60-fps").with_threshold("frame_time_ms", 16.7)
    }

    /// A fixture pairing `city-cruise` with that profile.
    fn fixture() -> PerformanceFixture {
        PerformanceFixture::new("city-cruise", profile())
    }

    #[test]
    fn before_after_results() {
        let before = Measurements::from([("frame_time_ms".to_string(), 25.0_f64)]);
        let after = Measurements::from([("frame_time_ms".to_string(), 12.0_f64)]);
        let run = BeforeAfter::new(fixture(), &before, &after);
        let result = run.evaluate();

        // Before the change the gate failed; after it passes.
        assert_eq!(result.before.len(), 1);
        assert!(!result.before[0].passed);
        assert_eq!(result.before[0].actual, 25.0);
        assert_eq!(result.after.len(), 1);
        assert!(result.after[0].passed);
        assert_eq!(result.after[0].actual, 12.0);
        assert_eq!(result.passed_gates.len(), 1);
        assert!(result.all_passed());
        assert!(result.missing_measurements.is_empty());
    }

    #[test]
    fn missing_measurements_reported() {
        // The after run measured nothing: the threshold is missing.
        let after = Measurements::new();
        let run = BeforeAfter::new(fixture(), &Measurements::new(), &after);
        let result = run.evaluate();
        assert_eq!(
            result.missing_measurements,
            vec!["frame_time_ms".to_string()]
        );
        assert!(result.after.is_empty());
        assert!(result.passed_gates.is_empty());
        assert!(!result.all_passed());

        // Partial measurements: the known metric is ignored, the unknown is
        // still reported missing.
        let partial = Measurements::from([("other_metric".to_string(), 1.0_f64)]);
        let run2 = BeforeAfter::new(fixture(), &partial, &partial);
        let result2 = run2.evaluate();
        assert_eq!(
            result2.missing_measurements,
            vec!["frame_time_ms".to_string()]
        );
        assert!(result2.after.is_empty());
    }

    #[test]
    fn failed_gates_listed() {
        // The change made things worse: before passed, after fails.
        let before = Measurements::from([("frame_time_ms".to_string(), 10.0_f64)]);
        let after = Measurements::from([("frame_time_ms".to_string(), 30.0_f64)]);
        let run = BeforeAfter::new(fixture(), &before, &after);
        let result = run.evaluate();
        assert!(result.before[0].passed);
        assert!(!result.after[0].passed);
        assert_eq!(result.failed_gates().len(), 1);
        assert!(!result.all_passed());

        // Studio shows failed gates alongside the proposal, per fixture.
        let mut report = ProfileReport::new();
        report.add(result);
        let failed = report.failed_gates();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, "city-cruise");
        assert_eq!(failed[0].1.name, "frame_time_ms");
        assert!(!report.all_passed());

        // A clean report passes everything.
        let good = Measurements::from([("frame_time_ms".to_string(), 8.0_f64)]);
        let clean_run = BeforeAfter::new(fixture(), &good, &good);
        let mut clean_report = ProfileReport::new();
        clean_report.add(clean_run.evaluate());
        assert!(clean_report.all_passed());
        assert!(clean_report.failed_gates().is_empty());
        assert!(clean_report.missing_measurements().is_empty());
    }
}
