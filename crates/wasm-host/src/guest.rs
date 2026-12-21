//! Host-facing guest abstraction.
//!
//! The [`Guest`] trait is the single seam the host drives, whether the guest
//! is a compiled wasm module ([`WasmGuest`](crate::WasmGuest)) or a pure-Rust
//! test double ([`ScriptedGuest`]). Everything above this trait — limits
//! enforcement, budget misses, log collection — is identical for both.

use arcana_gameplay_sdk::{Command, Event, Snapshot};

/// Errors a guest can return from [`Guest::step`] or while loading.
#[derive(Debug, thiserror::Error)]
pub enum GuestError {
    #[error("failed to load wasm module: {0}")]
    ModuleLoad(String),
    #[error("failed to instantiate wasm guest: {0}")]
    Instantiation(String),
    #[error("guest module is missing required export `{0}`")]
    MissingExport(&'static str),
    #[error("guest trapped during step: {0}")]
    Trap(String),
    #[error("guest returned an unusable output handle: {0}")]
    BadOutput(String),
    #[error("failed to access guest linear memory: {0}")]
    MemoryAccess(String),
    #[error("guest command batch was not valid JSON: {0}")]
    BadJson(String),
    #[error("snapshot handed to the guest was not valid JSON: {0}")]
    BadSnapshotJson(String),
    #[error("events handed to the guest were not valid JSON: {0}")]
    BadEventsJson(String),
}

/// One tick of guest logic, expressed over JSON so the same host code path
/// drives wasm guests and native test doubles.
///
/// Implementations must be pure functions of `(snapshot_json, events_json)`:
/// no randomness beyond what the host seeds, no I/O beyond the logging hook.
pub trait Guest {
    /// Process one tick and return the command batch the guest wants applied.
    ///
    /// `snapshot_json` is a serialized [`Snapshot`]; `events_json` is a
    /// serialized `Vec<[Event]>`. The returned [`Command`]s are validated
    /// against the host's [`GuestLimits`](arcana_gameplay_sdk::GuestLimits).
    fn step(&mut self, snapshot_json: &str, events_json: &str)
        -> Result<Vec<Command>, GuestError>;

    /// Log messages the guest emitted since the last drain.
    ///
    /// The default is empty; [`WasmGuest`](crate::WasmGuest) forwards the
    /// messages its `arcana_log` host hook collected.
    fn drain_log(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// The per-step tick closure a [`ScriptedGuest`] runs each step.
type StepFn = dyn FnMut(&Snapshot, &[Event]) -> Vec<Command>;

/// A pure-Rust guest used by tests and the first slice, so no wasm toolchain
/// is required to exercise the host.
///
/// It parses the JSON inputs into the SDK's typed [`Snapshot`]/[`Event`]
/// values, runs a configurable closure, and returns the resulting commands.
/// Two ready-made policies are provided:
///
/// - [`ScriptedGuest::echo`]: one `Score` command per input event (the same
///   policy the example wasm guest implements), for round-trip tests.
/// - [`ScriptedGuest::canned`]: return pre-recorded batches, one per step.
pub struct ScriptedGuest {
    step_fn: Box<StepFn>,
}

impl ScriptedGuest {
    /// Build a guest from an arbitrary tick function.
    pub fn new(f: impl Fn(&Snapshot, &[Event]) -> Vec<Command> + 'static) -> Self {
        Self {
            step_fn: Box::new(f),
        }
    }

    /// An echo guest: emits one `Command::Score` per input event, with
    /// `rule` set to `echo_<variant>` and `points` to the event index.
    pub fn echo() -> Self {
        Self::new(|_snapshot, events| {
            events
                .iter()
                .enumerate()
                .map(|(i, e)| Command::Score {
                    rule: format!("echo_{}", event_variant(e)),
                    points: i as i64,
                })
                .collect()
        })
    }

    /// A guest that returns `script[i]` on step `i`, and an empty batch once
    /// the script is exhausted.
    pub fn canned(script: Vec<Vec<Command>>) -> Self {
        let cursor = std::cell::Cell::new(0usize);
        Self::new(move |_snapshot, _events| {
            let i = cursor.get();
            cursor.set(i + 1);
            script.get(i).cloned().unwrap_or_default()
        })
    }
}

impl Guest for ScriptedGuest {
    fn step(&mut self, snapshot_json: &str, events_json: &str)
        -> Result<Vec<Command>, GuestError>
    {
        let snapshot: Snapshot = serde_json::from_str(snapshot_json)
            .map_err(|e| GuestError::BadSnapshotJson(e.to_string()))?;
        let events: Vec<Event> = serde_json::from_str(events_json)
            .map_err(|e| GuestError::BadEventsJson(e.to_string()))?;
        Ok((self.step_fn)(&snapshot, &events))
    }
}

/// Stable variant name for an [`Event`].
fn event_variant(e: &Event) -> &'static str {
    match e {
        Event::Action { .. } => "action",
        Event::Spawned { .. } => "spawned",
        Event::Despawned { .. } => "despawned",
        Event::Note { .. } => "note",
    }
}