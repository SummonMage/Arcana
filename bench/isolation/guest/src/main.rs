//! Checkpoint-rule wasm guest for `bench/isolation`.
//!
//! Mirrors the `Checkpoint` workload from `crates/gameplay-bench/src/lib.rs`
//! (`checkpoint_step` and its helpers): entities with `Position`/`PrevPosition`
//! components that cross into a checkpoint segment emit `Score` +
//! `SetComponent` commands, finish-line crossings emit `finish` + `Despawn`,
//! and `boost` action events mark entities `Boosted`. Points are
//! `100 + 10k + seeded jitter`, fully determined by the context seed.
//!
//! The host (`arcana-bench-isolation`) drives this guest through
//! `arcana-wasm-host`'s `WasmGuestHost` and cross-checks every batch against
//! the native rule output (`arcana-gameplay-bench::workload_step`), so a
//! divergence fails the run.
//!
//! Built for `wasm32-unknown-unknown` as a standalone crate; the artifact
//! `arcana-isolation-guest.wasm` is committed next to this Cargo.toml.
//! Rebuild:
//! ```text
//! nix-shell --run 'cd bench/isolation/guest && cargo build --release --target wasm32-unknown-unknown'
//! cp target/wasm32-unknown-unknown/release/arcana-isolation-guest.wasm .
//! ```
//!
//! The guest speaks the same ABI as `crates/wasm-host/guest` (the echo
//! example): the host writes a JSON `{"snapshot":…,"events":…}` step input
//! into guest linear memory at `INPUT_BASE` and calls
//! `arcana_step(ptr, len)`; the guest returns `(ptr << 32) | len` of a JSON
//! `Vec<Command>`, or `0` for an empty batch.

use arcana_gameplay_sdk::{Command, Event, GameplaySdk, Snapshot};
use serde::Deserialize;
use serde_json::Value;

/// The JSON input the host writes into guest memory for each tick.
#[derive(Deserialize)]
struct StepInput {
    snapshot: Snapshot,
    events: Vec<Event>,
}

// ---------------------------------------------------------------------------
// Deterministic helpers — mirrors of the private helpers in
// crates/gameplay-bench/src/lib.rs (same constants, same mixing).
// ---------------------------------------------------------------------------

/// Checkpoint spacing in metres — mirrors `CHECKPOINT_SPACING_M`.
const CHECKPOINT_SPACING_M: f64 = 50.0;
/// Track length in metres — mirrors `TRACK_LENGTH_M`.
const TRACK_LENGTH_M: f64 = 500.0;

/// splitmix64 finalizer — mirrors `arcana_gameplay_bench::splitmix64`.
fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Deterministic fold of u64 parts — mirrors `arcana_gameplay_bench::seeded`.
fn seeded(parts: &[u64]) -> u64 {
    let mut acc = 0x9E37_79B9_7F4A_7C15u64;
    for &p in parts {
        acc = splitmix64(acc ^ p);
    }
    acc
}

/// FNV-1a hash of an entity key — mirrors `arcana_gameplay_bench::key_hash`.
fn key_hash(key: &str) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}

/// Read a u64 from snapshot context — mirrors `arcana_gameplay_bench::context_u64`.
fn context_u64(snapshot: &Snapshot, key: &str) -> u64 {
    snapshot
        .context
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// True when `event` is an `Action` named `action` targeting `key` — mirrors
/// `arcana_gameplay_bench::is_action_for`.
fn is_action_for(event: &Event, action: &str, key: &str) -> bool {
    match event {
        Event::Action { action: a, params } => {
            a == action && params.get("entity").and_then(Value::as_str) == Some(key)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// The checkpoint rule — mirror of `checkpoint_step` (lib.rs:263).
// ---------------------------------------------------------------------------

/// Compute the checkpoint command batch for one tick. Mirrors
/// `checkpoint_step` in `crates/gameplay-bench/src/lib.rs`.
fn checkpoint_step(snapshot: &Snapshot, events: &[Event]) -> Vec<Command> {
    let seed = context_u64(snapshot, "seed");
    let spacing = snapshot
        .context
        .get("checkpoint_spacing")
        .and_then(Value::as_f64)
        .unwrap_or(CHECKPOINT_SPACING_M);
    let track = snapshot
        .context
        .get("track_length")
        .and_then(Value::as_f64)
        .unwrap_or(TRACK_LENGTH_M);
    let mut out = Vec::new();
    for entity in &snapshot.entities {
        let Some(pos) = entity.component("Position").and_then(Value::as_f64) else {
            continue;
        };
        let Some(prev) = entity.component("PrevPosition").and_then(Value::as_f64) else {
            continue;
        };
        if spacing > 0.0 {
            let idx = (pos / spacing).floor() as i64;
            let pidx = (prev / spacing).floor() as i64;
            if idx > pidx {
                for k in (pidx + 1)..=idx {
                    let points =
                        100 + k * 10 + (seeded(&[seed, k as u64, 0x09E1_D5C0]) % 50) as i64;
                    out.push(Command::Score {
                        rule: format!("checkpoint_{k}"),
                        points,
                    });
                }
                out.push(Command::SetComponent {
                    entity: entity.key.clone(),
                    kind: "LastCheckpoint".to_string(),
                    value: Value::from(idx),
                });
            }
        }
        if prev < track && pos >= track {
            out.push(Command::Score {
                rule: "finish".to_string(),
                points: 1000,
            });
            out.push(Command::Despawn {
                entity: entity.key.clone(),
            });
        }
        if events
            .iter()
            .any(|e| is_action_for(e, "boost", &entity.key))
        {
            out.push(Command::SetComponent {
                entity: entity.key.clone(),
                kind: "Boosted".to_string(),
                value: Value::from(true),
            });
        }
    }
    out
}

/// The guest behind the `arcana_step` ABI.
struct CheckpointGuest;

impl GameplaySdk for CheckpointGuest {
    fn name(&self) -> &'static str {
        "arcana-isolation-guest"
    }

    fn step(&self, snapshot: &Snapshot, events: &[Event]) -> Vec<Command> {
        checkpoint_step(snapshot, events)
    }
}

// ---------------------------------------------------------------------------
// Guest ABI (mirrors crates/wasm-host/guest/src/main.rs)
// ---------------------------------------------------------------------------

/// Reused output buffer. The host reads it immediately after the call and
/// before the next step, so clearing/extending between steps is safe.
static mut OUTPUT: Vec<u8> = Vec::new();

/// The guest entry point.
///
/// # Safety
///
/// `input_ptr`/`input_len` must describe a readable region of guest linear
/// memory containing the JSON step input written by the host.
#[no_mangle]
#[allow(static_mut_refs)]
pub extern "C" fn arcana_step(input_ptr: i64, input_len: i64) -> i64 {
    let input_bytes: &[u8] =
        unsafe { std::slice::from_raw_parts(input_ptr as *const u8, input_len.max(0) as usize) };
    let parsed: StepInput = match serde_json::from_slice(input_bytes) {
        Ok(p) => p,
        Err(_) => return 0, // signal an empty batch on malformed input
    };

    let commands = CheckpointGuest.step(&parsed.snapshot, &parsed.events);
    let out = serde_json::to_vec(&commands).unwrap_or_else(|_| b"[]".to_vec());

    // SAFETY: single-threaded guest; `OUTPUT` is not borrowed elsewhere while
    // we mutate it, and the returned pointer stays valid until the next call.
    unsafe {
        OUTPUT.clear();
        OUTPUT.extend_from_slice(&out);
        if OUTPUT.is_empty() {
            return 0;
        }
        ((OUTPUT.as_ptr() as i64) << 32) | (OUTPUT.len() as i64)
    }
}

fn main() {}

#[cfg(test)]
mod scenario_repro {
    use super::*;
    use arcana_gameplay_sdk::{Event, Snapshot, SnapshotEntity};
    use serde_json::{json, Value};

    fn splitmix64(x: u64) -> u64 {
        let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[test]
    fn scenario_step_zero_does_not_panic() {
        let seed: u64 = 0x4C09;
        let n = 32usize;
        let mut positions = vec![0.0f64; n];
        let mut prev = vec![0.0f64; n];
        // tick 0: positions stay 0, prev 0 (matches checkpoint_vectors tick 0)
        let entities: Vec<SnapshotEntity> = (0..n)
            .map(|i| SnapshotEntity {
                key: format!("racer-{i}"),
                components: vec![
                    ("Position".to_string(), Value::from(positions[i])),
                    ("PrevPosition".to_string(), Value::from(prev[i])),
                ],
            })
            .collect();
        let mut context = serde_json::Map::new();
        context.insert("seed".to_string(), Value::from(seed));
        context.insert("checkpoint_spacing".to_string(), Value::from(40.0f64));
        context.insert("track_length".to_string(), Value::from(300.0f64));
        let snapshot = Snapshot { tick: 0, entities, context };
        let events: Vec<Event> = vec![];
        let cmds = CheckpointGuest.step(&snapshot, &events);
        eprintln!("repro: {} commands", cmds.len());
    }
}

#[cfg(test)]
mod roundtrip_repro {
    use super::*;
    use arcana_gameplay_sdk::{Event, Snapshot, SnapshotEntity};
    use serde_json::Value;

    #[test]
    fn step_input_json_roundtrip() {
        // Mimic the host: serialize a 32-entity snapshot + events, then
        // deserialize as StepInput (the exact path arcana_step takes).
        let n = 32usize;
        let mut entities = Vec::with_capacity(n);
        for i in 0..n {
            entities.push(SnapshotEntity {
                key: format!("racer-{i}"),
                components: vec![
                    ("Position".to_string(), Value::from(0.0f64)),
                    ("PrevPosition".to_string(), Value::from(0.0f64)),
                ],
            });
        }
        let mut context = serde_json::Map::new();
        context.insert("seed".to_string(), Value::from(0x4C09u64));
        let snapshot = Snapshot { tick: 0, entities, context };
        let events: Vec<Event> = vec![];

        // Host side: build the wrapper JSON exactly like wasm_guest::step.
        let snap_json = serde_json::to_string(&snapshot).unwrap();
        let ev_json = serde_json::to_string(&events).unwrap();
        let input = format!(r#"{{"snapshot":{},"events":{}}}"#, snap_json, ev_json);

        // Guest side: deserialize as StepInput.
        let parsed: StepInput = serde_json::from_slice(input.as_bytes()).expect("roundtrip");
        eprintln!("roundtrip: tick={} entities={}", parsed.snapshot.tick, parsed.snapshot.entities.len());
        let cmds = CheckpointGuest.step(&parsed.snapshot, &parsed.events);
        eprintln!("roundtrip: {} commands", cmds.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_rule_matches_checkpoint_semantics() {
        // Mirrors the Checkpoint scenario: entities crossing into a
        // checkpoint segment emit Score + SetComponent; finish crossings emit
        // finish + Despawn; boost events mark entities.
        let mut context = serde_json::Map::new();
        context.insert("seed".to_string(), serde_json::json!(0x4C09));
        let components = vec![
            ("Position".to_string(), serde_json::json!(120.0)),
            ("PrevPosition".to_string(), serde_json::json!(40.0)),
        ];
        let snapshot = Snapshot {
            tick: 1,
            entities: vec![arcana_gameplay_sdk::SnapshotEntity {
                key: "agent-1".to_string(),
                components,
            }],
            context,
        };
        let mut params = serde_json::Map::new();
        params.insert("entity".to_string(), serde_json::json!("agent-1"));
        let events = vec![Event::Action {
            action: "boost".to_string(),
            params,
        }];
        let commands = CheckpointGuest.step(&snapshot, &events);
        // Crossing from segment 0 to 2 emits checkpoint_1 + checkpoint_2
        // scores, a LastCheckpoint update, and the boost SetComponent.
        let scores: Vec<&str> = commands
            .iter()
            .filter_map(|c| match c {
                Command::Score { rule, .. } => Some(rule.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(scores, ["checkpoint_1", "checkpoint_2"]);
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::SetComponent { kind, .. } if kind == "LastCheckpoint"
        )));
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::SetComponent { kind, .. } if kind == "Boosted"
        )));
    }
}
