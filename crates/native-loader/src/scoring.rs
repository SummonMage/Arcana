//! The reference scoring workload: a fixed, reproducible baseline that a native
//! plugin's scoring is recorded against and replayed from.
//!
//! This is the host-side half of the Phase 1a "trusted native plugin iteration"
//! story. [`run_scoring`] feeds a fixed sequence of deltas through a plugin's
//! `tick` entry and records what came back — the input, the tick count, the
//! final score and a hash of the output bytes — as a [`ScoringBaseline`]. A
//! committed baseline lets a change in the plugin's scoring show up as a
//! mismatch, the same way the `checks` crate pins a Foundry Mile race.
//!
//! The workload speaks the sample plugin's protocol: each tick is fed
//! `{"value": <delta>}` and the plugin reports its running `{"score": <n>}`.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::loader::{NativePlugin, PluginError};

/// The fixed scoring workload the baseline is recorded against.
///
/// These deltas are fed one per tick; the running score after the last is the
/// baseline score. Keeping the workload a constant means the recorded baseline
/// and the replay test always agree on the input.
pub const SCORING_WORKLOAD: &[f64] = &[1.0, 2.5, 0.5, 3.25, -0.75];

/// A recorded baseline of a fixed scoring workload.
///
/// Records what the plugin produced so a change in its scoring is visible: the
/// [`input`](Self::input) deltas fed, the [`ticks`](Self::ticks) run, the final
/// [`score`](Self::score), and an [`output_hash`](Self::output_hash) over the
/// per-tick output bytes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScoringBaseline {
    /// The fixed workload's input deltas, one per tick.
    pub input: Vec<f64>,
    /// The number of ticks the workload ran.
    pub ticks: usize,
    /// The final running score the plugin reported.
    pub score: f64,
    /// A SHA-256 hash (hex) of the concatenated per-tick output bytes.
    pub output_hash: String,
}

/// Run the fixed scoring workload against `plugin` and record the baseline.
///
/// Each delta in [`SCORING_WORKLOAD`] is fed as `{"value": <delta>}` through
/// the plugin's `tick` entry, and the reported `{"score": <n>}` is collected.
/// The instance is initialized before the first tick and shut down after the
/// last, so the call is self-contained and repeatable.
///
/// # Errors
///
/// Propagates [`PluginError`] from the plugin calls, and
/// [`PluginError::InvalidPayload`] when a payload fails to serialize or parse,
/// or an output carries no score.
pub fn run_scoring(plugin: &NativePlugin, instance: u32) -> Result<ScoringBaseline, PluginError> {
    run_scoring_with(plugin, instance, SCORING_WORKLOAD)
}

/// Run `input` through `plugin` as a scoring workload and record the baseline.
///
/// This is [`run_scoring`] with an explicit input; the fixed-workload convenience
/// wrapper delegates here.
///
/// # Errors
///
/// As [`run_scoring`].
pub fn run_scoring_with(
    plugin: &NativePlugin,
    instance: u32,
    input: &[f64],
) -> Result<ScoringBaseline, PluginError> {
    plugin.init(instance)?;

    let mut outputs = Vec::new();
    let mut score = 0.0_f64;
    for &value in input {
        let payload = serde_json::to_vec(&json!({ "value": value }))
            .map_err(|error| PluginError::InvalidPayload(error.to_string()))?;
        let output = plugin.tick(instance, &payload)?;
        let reported: Value = serde_json::from_slice(&output)
            .map_err(|error| PluginError::InvalidPayload(error.to_string()))?;
        score = reported
            .get("score")
            .and_then(Value::as_f64)
            .ok_or_else(|| {
                PluginError::InvalidPayload("the plugin output carries no score".to_string())
            })?;
        outputs.extend_from_slice(&output);
    }

    plugin.shutdown(instance);

    let mut hasher = Sha256::new();
    hasher.update(&outputs);
    Ok(ScoringBaseline {
        input: input.to_vec(),
        ticks: input.len(),
        score,
        output_hash: hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::tests::sample_plugin_path;

    // Each test gets its own instance id. The sample plugin keeps its state in
    // a process-wide map keyed by instance id, and the test harness runs tests
    // in parallel threads, so two tests sharing an id would interleave their
    // init/tick/shutdown calls and corrupt each other's scores.

    #[test]
    fn the_scoring_baseline_is_deterministic() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let first = run_scoring(&plugin, 301).expect("the baseline records");
        let second = run_scoring(&plugin, 301).expect("the baseline records again");
        assert_eq!(first, second, "the same plugin produces the same baseline");
    }

    #[test]
    fn the_scoring_baseline_matches_its_workload() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let baseline = run_scoring(&plugin, 302).expect("the baseline records");

        assert_eq!(
            baseline.input, SCORING_WORKLOAD,
            "the baseline records the input"
        );
        assert_eq!(
            baseline.ticks,
            SCORING_WORKLOAD.len(),
            "the tick count matches"
        );
        assert_eq!(
            baseline.output_hash.len(),
            64,
            "the output hash is a SHA-256 hex string"
        );

        // The sample accumulates value * 1000 per tick in thousandths, so the
        // final score is the exact sum of the workload's deltas.
        let expected: f64 = SCORING_WORKLOAD.iter().sum();
        assert!(
            (baseline.score - expected).abs() < 1e-9,
            "the final score {} is the workload sum {expected}",
            baseline.score
        );
    }

    #[test]
    fn a_different_workload_scores_differently() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let baseline = run_scoring_with(&plugin, 303, &[2.0, 2.0]).expect("the baseline records");
        assert_eq!(baseline.ticks, 2);
        assert!((baseline.score - 4.0).abs() < 1e-9, "2.0 + 2.0 scores 4.0");
    }

    /// Load the committed scoring baseline fixture.
    fn load_baseline() -> ScoringBaseline {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/scoring.json");
        serde_json::from_slice(&std::fs::read(&path).expect("the fixture is committed"))
            .expect("the fixture parses")
    }

    #[test]
    fn the_recorded_baseline_is_reproducible() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let fresh = run_scoring(&plugin, 304).expect("the baseline records");
        let recorded = load_baseline();
        assert_eq!(
            fresh, recorded,
            "a fresh scoring run reproduces the committed baseline"
        );
    }
}
