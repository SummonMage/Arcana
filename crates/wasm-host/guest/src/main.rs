//! Example wasm guest for the Arcana gameplay SDK contract.
//!
//! This guest speaks the [`arcana_step`] ABI documented in
//! `crates/wasm-host/README.md`:
//!
//! - the host writes a JSON step input into guest linear memory and calls
//!   `arcana_step(input_ptr, input_len)`;
//! - the guest reads it, runs one tick of logic, serializes a JSON command
//!   batch into a static buffer, and returns `(ptr << 32) | len`;
//! - the guest may call the host-provided `arcana_log(ptr, len)` to emit log
//!   lines the host collects.
//!
//! The logic here is a deliberate *echo* guest: one `Score` command per input
//! event, so the host-side tests can assert the same output the native
//! `ScriptedGuest::echo` produces. It implements the SDK's [`GameplaySdk`]
//! trait for the typed tick and keeps the wasm entry point thin.
//!
//! Build with:
//!
//! ```text
//! rustup run nightly cargo build -p arcana-guest-example \
//!     --target wasm32-unknown-unknown --release
//! ```
//!
//! then copy `target/wasm32-unknown-unknown/release/arcana-guest-example.wasm`
//! to `crates/wasm-host/guest/arcana-guest-example.wasm` (the path the host
//! tests load).

use arcana_gameplay_sdk::{Command, Event, GameplaySdk, Snapshot};
use serde::Deserialize;

// Host-provided logging function, imported from the `"arcana"` module.
//
// On wasm this is an import the host fills in; on other targets (so the
// crate still compiles as a workspace member) it is a local no-op stub.
#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "arcana")]
extern "C" {
    fn arcana_log(ptr: i64, len: i64);
}

#[cfg(not(target_arch = "wasm32"))]
fn arcana_log(_ptr: i64, _len: i64) {}

/// The JSON the host writes into guest linear memory for one step.
///
/// This mirrors the host-side wrapper built in `WasmGuest::step`.
#[derive(Deserialize)]
struct StepInput {
    snapshot: Snapshot,
    events: Vec<Event>,
}

/// The echo guest: one `Score` command per input event.
struct EchoGuest;

impl GameplaySdk for EchoGuest {
    fn name(&self) -> &'static str {
        "echo-example"
    }

    fn step(&self, _snapshot: &Snapshot, events: &[Event]) -> Vec<Command> {
        events
            .iter()
            .enumerate()
            .map(|(i, e)| Command::Score {
                rule: format!("echo_{}", event_variant(e)),
                points: i as i64,
            })
            .collect()
    }
}

/// Stable variant name for an [`Event`], used to build the echo rule.
fn event_variant(e: &Event) -> &'static str {
    match e {
        Event::Action { .. } => "action",
        Event::Spawned { .. } => "spawned",
        Event::Despawned { .. } => "despawned",
        Event::Note { .. } => "note",
    }
}

/// Emit a log line through the host's `arcana_log`.
///
/// On wasm32 `arcana_log` is an `extern "C"` import, so the call is `unsafe`;
/// on other targets it is a safe local stub, so no `unsafe` is needed.
#[cfg(target_arch = "wasm32")]
fn log(s: &str) {
    // SAFETY: the bytes of `s` live in guest linear memory for the duration
    // of the call, and the host only reads `len` bytes from `ptr`.
    unsafe { arcana_log(s.as_ptr() as i64, s.len() as i64) };
}

#[cfg(not(target_arch = "wasm32"))]
fn log(s: &str) {
    arcana_log(s.as_ptr() as i64, s.len() as i64);
}

/// Reused output buffer. The host reads it immediately after the call and
/// before the next step, so clearing/extending between steps is safe.
static mut OUTPUT: Vec<u8> = Vec::new();

/// The guest entry point. See the module docs and `crates/wasm-host/README.md`
/// for the full ABI.
///
/// # Safety
///
/// `input_ptr`/`input_len` must describe a readable region of guest linear
/// memory containing the JSON step input written by the host.
#[no_mangle]
#[allow(static_mut_refs)]
pub extern "C" fn arcana_step(input_ptr: i64, input_len: i64) -> i64 {
    // Read the step input the host wrote into our linear memory.
    let input_bytes: &[u8] =
        unsafe { std::slice::from_raw_parts(input_ptr as *const u8, input_len.max(0) as usize) };
    let parsed: StepInput = match serde_json::from_slice(input_bytes) {
        Ok(p) => p,
        Err(_) => return 0, // signal an empty batch on malformed input
    };

    log(&format!(
        "echo-example: tick {} with {} event(s)",
        parsed.snapshot.tick,
        parsed.events.len()
    ));

    let guest = EchoGuest;
    let commands = guest.step(&parsed.snapshot, &parsed.events);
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
mod tests {
    use super::*;
    use arcana_gameplay_sdk::Event;
    use serde_json::json;

    #[test]
    fn echo_guest_emits_one_score_per_event() {
        let events = vec![
            Event::Spawned { key: "a".into() },
            Event::Note {
                message: "hi".into(),
            },
        ];
        let snap = Snapshot::default();
        let cmds = EchoGuest.step(&snap, &events);
        assert_eq!(cmds.len(), 2);
        assert!(
            matches!(&cmds[0], Command::Score { rule, points } if rule == "echo_spawned" && *points == 0)
        );
        assert!(
            matches!(&cmds[1], Command::Score { rule, points } if rule == "echo_note" && *points == 1)
        );
        let _ = json!(null);
    }
}
