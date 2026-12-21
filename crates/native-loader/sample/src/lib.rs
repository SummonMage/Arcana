//! A sample native plugin for Arcana: a dynamic library that scores input
//! values.
//!
//! This is the reference implementation of the [native entry
//! table](https://docs.rs/arcana-native-loader): a plugin that accumulates a
//! running score from the values it is handed each tick. MAGE generates the
//! same kind of plugin later, so this crate doubles as the template and as the
//! fixture the loader tests load.
//!
//! # The protocol
//!
//! Each tick the host passes a JSON object `{"value": <number>}` — a score
//! delta — and reads back `{"score": <number>}`, the instance's running score.
//! State transfers (for a hot reload) use `{"score_milli": <integer>}`, the
//! score in thousandths, so a snapshot round-trips exactly.
//!
//! The score is kept in thousandths (`i64`) rather than as a float, so
//! accumulation and snapshot/restore are deterministic and exact.

#![allow(unsafe_code)] // the C ABI boundary takes raw pointers by design

use std::collections::BTreeMap;
use std::sync::Mutex;

use arcana_native_loader::abi::ArcanaPluginEntry;

/// Per-instance score, in thousandths, keyed by the host's opaque instance id.
///
/// A `Mutex` keeps the plugin thread-safe without `unsafe`; the loader calls
/// one instance at a time, so contention never matters in practice.
static STATES: Mutex<BTreeMap<u32, i64>> = Mutex::new(BTreeMap::new());

/// A tick input: a score delta.
#[derive(serde::Deserialize)]
struct TickInput {
    value: f64,
}

/// A tick output: the instance's running score.
#[derive(serde::Serialize)]
struct TickOutput {
    score: f64,
}

/// A transferred state snapshot: the score in thousandths.
#[derive(serde::Serialize, serde::Deserialize)]
struct StateSnapshot {
    score_milli: i64,
}

/// Create instance `plugin_id` with a zero score.
extern "C" fn init(plugin_id: u32) -> i32 {
    let mut states = match STATES.lock() {
        Ok(states) => states,
        Err(_) => return 1,
    };
    states.insert(plugin_id, 0);
    0
}

/// Add the tick's `value` to instance `plugin_id`'s score and write the new
/// score as JSON.
extern "C" fn tick(
    plugin_id: u32,
    input: *const u8,
    input_len: usize,
    output: *mut u8,
    output_cap: usize,
) -> i64 {
    // SAFETY: the host guarantees `input` points to `input_len` readable bytes
    // and `output` to `output_cap` writable bytes for the duration of the call.
    let input = unsafe { std::slice::from_raw_parts(input, input_len) };
    let output = unsafe { std::slice::from_raw_parts_mut(output, output_cap) };

    let parsed: TickInput = match serde_json::from_slice(input) {
        Ok(parsed) => parsed,
        Err(_) => return -1,
    };
    let delta = (parsed.value * 1000.0).round() as i64;

    let score_milli = {
        let mut states = match STATES.lock() {
            Ok(states) => states,
            Err(_) => return -1,
        };
        let score = states.entry(plugin_id).or_insert(0);
        *score = score.saturating_add(delta);
        *score
    };

    let out = match serde_json::to_vec(&TickOutput {
        score: score_milli as f64 / 1000.0,
    }) {
        Ok(out) => out,
        Err(_) => return -1,
    };
    if out.len() > output.len() {
        return -1;
    }
    output[..out.len()].copy_from_slice(&out);
    out.len() as i64
}

/// Serialize instance `plugin_id`'s score for transfer.
extern "C" fn snapshot(plugin_id: u32, output: *mut u8, output_cap: usize) -> i64 {
    // SAFETY: the host guarantees `output` points to `output_cap` writable
    // bytes for the duration of the call.
    let output = unsafe { std::slice::from_raw_parts_mut(output, output_cap) };

    let score_milli = {
        let states = match STATES.lock() {
            Ok(states) => states,
            Err(_) => return -1,
        };
        match states.get(&plugin_id) {
            Some(score) => *score,
            None => return -1,
        }
    };

    let out = match serde_json::to_vec(&StateSnapshot { score_milli }) {
        Ok(out) => out,
        Err(_) => return -1,
    };
    if out.len() > output.len() {
        return -1;
    }
    output[..out.len()].copy_from_slice(&out);
    out.len() as i64
}

/// Restore instance `plugin_id`'s score from a transfer.
extern "C" fn restore(plugin_id: u32, data: *const u8, data_len: usize) -> i32 {
    // SAFETY: the host guarantees `data` points to `data_len` readable bytes
    // for the duration of the call.
    let data = unsafe { std::slice::from_raw_parts(data, data_len) };

    let snapshot: StateSnapshot = match serde_json::from_slice(data) {
        Ok(snapshot) => snapshot,
        Err(_) => return 1,
    };
    let mut states = match STATES.lock() {
        Ok(states) => states,
        Err(_) => return 1,
    };
    states.insert(plugin_id, snapshot.score_milli);
    0
}

/// Drop instance `plugin_id`'s state.
extern "C" fn shutdown(plugin_id: u32) {
    if let Ok(mut states) = STATES.lock() {
        states.remove(&plugin_id);
    }
}

/// The plugin's entry table, stamped with the host's current ABI version and
/// layout size by [`ArcanaPluginEntry::new`].
static ENTRY: ArcanaPluginEntry = ArcanaPluginEntry::new(
    Some(init),
    Some(tick),
    Some(snapshot),
    Some(restore),
    Some(shutdown),
);

/// The symbol the host resolves to load this plugin.
///
/// Returns a pointer to the static [`ENTRY`] table, which lives as long as the
/// library.
#[no_mangle]
pub extern "C" fn arcana_plugin_entry() -> *const ArcanaPluginEntry {
    &ENTRY
}
