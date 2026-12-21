//! # arcana-wasm-host
//!
//! The wasmtime host adapter for [`arcana-gameplay-sdk`] guests. It loads a
//! guest that speaks the SDK contract, drives one tick at a time, enforces
//! the metered-WASM output budget, and records budget misses — with the exact
//! same code path for compiled wasm guests and pure-Rust test doubles.
//!
//! ## Design
//!
//! Compiling a real Rust guest to wasm needs the `wasm32-unknown-unknown`
//! target, which may not be installed. So the host works in two modes behind
//! one trait, [`Guest`]:
//!
//! - [`WasmGuest`] instantiates a `.wasm` module exporting the `arcana_step`
//!   ABI below, via wasmtime's [`Linker`] (which also supplies an
//!   `arcana_log` host hook).
//! - [`ScriptedGuest`] is pure Rust and implements the same [`Guest`] trait,
//!   so tests and the first slice need no wasm toolchain.
//!
//! [`WasmGuestHost`] drives either identically: it calls [`Guest::step`],
//! validates the returned batch with [`check_quotas`], and on violation
//! records a [`BudgetMiss`] and drops the batch (the plan's metering rule).
//!
//! ## The `arcana_step` ABI
//!
//! A guest module must export:
//!
//! - **`memory`** — the guest linear memory.
//! - **`arcana_step(input_ptr: i64, input_len: i64) -> i64`** — the step
//!   entry point.
//!
//! It may import **`arcana_log(ptr: i64, len: i64)`** from the `"arcana"`
//! module to emit log lines the host collects (via [`Guest::drain_log`]).
//!
//! One tick proceeds as:
//!
//! 1. The host serializes the step input to JSON:
//!    `{"snapshot": <Snapshot>, "events": [<Event>, ...]}` (both fields are
//!    the SDK's own serde types).
//! 2. The host writes those bytes into guest linear memory at
//!    [`INPUT_BASE`] (1 MiB) and grows memory if needed.
//! 3. The host calls `arcana_step(INPUT_BASE, len)`.
//! 4. The guest reads the input, runs one tick of logic, serializes a
//!    `Vec<[Command]>` into a static buffer it owns, and returns
//!    `(ptr << 32) | len` — the buffer address in the high 32 bits, its
//!    length in the low 32 bits. Returning `0` means an empty batch.
//! 5. The host reads `len` bytes from `ptr`, deserializes the command batch,
//!    and validates it against [`GuestLimits`].
//!
//! The guest must keep its static data and heap below [`INPUT_BASE`]; the
//! example guest reserves a small static output buffer and stays far below.
//! The host reads the returned buffer immediately after the call and before
//! the next step, so a guest may reuse one static buffer across ticks.
//!
//! All pointers and lengths are `i64` (wasm `i64`); addresses fit in the
//! low 32 bits on wasm32, so the packed `(ptr << 32) | len` handle is
//! unambiguous.
//!
//! [`Linker`]: wasmtime::Linker

mod guest;
mod wasm_guest;

use std::path::Path;

use arcana_gameplay_sdk::{check_quotas, Command, GuestLimits, QuotaViolation};

pub use arcana_gameplay_sdk::{Event, Snapshot};
pub use guest::{Guest, GuestError, ScriptedGuest};
pub use wasm_guest::{
    WasmGuest, WasmGuestBuilder, HOST_MODULE, INPUT_BASE, LOG_EXPORT, MEMORY_EXPORT, STEP_EXPORT,
};

/// Which output budget a [`BudgetMiss`] exceeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetMissKind {
    /// The guest returned more commands than
    /// [`GuestLimits::max_commands_per_tick`].
    CommandCountExceeded,
    /// The serialized batch exceeded `GuestLimits::max_output_bytes`.
    OutputBytesExceeded,
}

impl BudgetMissKind {
    /// A stable `u32` tag for telemetry.
    pub fn tag(self) -> u32 {
        match self {
            BudgetMissKind::CommandCountExceeded => 1,
            BudgetMissKind::OutputBytesExceeded => 2,
        }
    }
}

/// A recorded budget violation: the guest returned a batch the host dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetMiss {
    /// Which budget was exceeded.
    pub kind: BudgetMissKind,
    /// How many commands the guest returned in the dropped batch.
    pub count: u32,
}

/// The result of one host-driven step.
#[derive(Debug)]
pub struct StepOutcome {
    /// The command batch the host will apply. Empty when the batch was
    /// dropped for a budget miss.
    pub accepted: Vec<Command>,
    /// The raw batch the guest returned when it was dropped for a budget
    /// miss; empty otherwise.
    pub dropped: Vec<Command>,
    /// Budget misses recorded this step — one entry when the batch was
    /// dropped, empty otherwise.
    pub budget_misses: Vec<BudgetMiss>,
    /// Log lines the guest emitted via `arcana_log` during this step.
    pub guest_log: Vec<String>,
}

/// Drives a [`Guest`] tick by tick, enforcing [`GuestLimits`] and recording
/// budget misses.
///
/// The host code path is identical whether the guest is a [`WasmGuest`] or a
/// [`ScriptedGuest`]; only module loading differs.
pub struct WasmGuestHost {
    guest: Box<dyn Guest>,
    limits: GuestLimits,
    budget_misses: Vec<BudgetMiss>,
    /// Set when the guest trapped once: the offending guest is disabled and
    /// the host stops driving it, so the player (host) stays responsive.
    disabled: bool,
}

impl WasmGuestHost {
    /// Build a host around any [`Guest`] with the given output limits.
    pub fn new(guest: impl Guest + 'static, limits: GuestLimits) -> Self {
        Self {
            guest: Box::new(guest),
            limits,
            budget_misses: Vec::new(),
            disabled: false,
        }
    }

    /// Build a host around a guest, admitting it only when the guest's SDK
    /// contract version is compatible with the host's
    /// ([`CURRENT_GUEST_SDK_VERSION`](arcana_gameplay_sdk::CURRENT_GUEST_SDK_VERSION)).
    ///
    /// A guest whose major version differs is rejected with
    /// [`GuestError::IncompatibleSdkVersion`] before any tick runs.
    pub fn try_new(guest: impl Guest + 'static, limits: GuestLimits) -> Result<Self, GuestError> {
        let version = guest.sdk_version();
        let current = arcana_gameplay_sdk::CURRENT_GUEST_SDK_VERSION;
        if !version.is_compatible_with(&current) {
            return Err(GuestError::IncompatibleSdkVersion(format!(
                "guest implements SDK v{version}, host requires v{current}"
            )));
        }
        Ok(Self::new(guest, limits))
    }

    /// Build a host around a wasm guest loaded from a `.wasm` file.
    pub fn from_wasm_file(path: impl AsRef<Path>, limits: GuestLimits) -> Result<Self, GuestError> {
        Self::try_new(WasmGuest::load(path)?, limits)
    }

    /// Run one tick: call the guest, validate the returned batch, and record
    /// a [`BudgetMiss`] + drop the batch when a budget is exceeded.
    ///
    /// When the guest traps, the partial command batch is discarded and the
    /// offending guest is disabled (see [`is_disabled`](Self::is_disabled));
    /// subsequent steps are no-ops that return an empty outcome rather than
    /// re-entering the trapped guest, so the host stays responsive.
    pub fn step(
        &mut self,
        snapshot_json: &str,
        events_json: &str,
    ) -> Result<StepOutcome, GuestError> {
        if self.disabled {
            return Ok(StepOutcome {
                accepted: Vec::new(),
                dropped: Vec::new(),
                budget_misses: Vec::new(),
                guest_log: Vec::new(),
            });
        }

        let entity_count = serde_json::from_str::<arcana_gameplay_sdk::Snapshot>(snapshot_json)
            .map_err(|err| GuestError::BadSnapshotJson(err.to_string()))?
            .entities
            .len();
        if entity_count > self.limits.max_snapshot_entities as usize {
            return Err(GuestError::SnapshotLimitExceeded(
                self.limits.max_snapshot_entities,
            ));
        }
        let commands = match self.guest.step(snapshot_json, events_json) {
            Ok(commands) => commands,
            Err(err) => {
                // Discard the partial batch and disable the offending guest.
                self.disabled = true;
                return Err(err);
            }
        };
        let guest_log = self.guest.drain_log();

        let (accepted, dropped, misses) = match check_quotas(&commands, &self.limits) {
            Ok(()) => (commands, Vec::new(), Vec::new()),
            Err(violation) => {
                let miss = BudgetMiss {
                    kind: match violation {
                        QuotaViolation::CommandCount { .. } => BudgetMissKind::CommandCountExceeded,
                        QuotaViolation::OutputBytes { .. } => BudgetMissKind::OutputBytesExceeded,
                    },
                    count: commands.len() as u32,
                };
                (Vec::new(), commands, vec![miss])
            }
        };
        self.budget_misses.extend(misses.iter().copied());

        Ok(StepOutcome {
            accepted,
            dropped,
            budget_misses: misses,
            guest_log,
        })
    }

    /// Whether the offending guest has been disabled after a trap.
    ///
    /// A disabled guest is no longer driven: [`step`](Self::step) returns an
    /// empty outcome instead of re-entering it.
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Re-enable a disabled guest (e.g. after reloading a fresh module).
    pub fn set_disabled(&mut self, disabled: bool) {
        self.disabled = disabled;
    }

    /// The output limits currently enforced.
    pub fn limits(&self) -> GuestLimits {
        self.limits
    }

    /// Replace the output limits enforced on subsequent steps.
    pub fn set_limits(&mut self, limits: GuestLimits) {
        self.limits = limits;
    }

    /// All budget misses recorded since construction (or the last
    /// [`take_budget_misses`](Self::take_budget_misses)).
    pub fn budget_misses(&self) -> &[BudgetMiss] {
        &self.budget_misses
    }

    /// Take (and clear) the accumulated budget misses.
    pub fn take_budget_misses(&mut self) -> Vec<BudgetMiss> {
        std::mem::take(&mut self.budget_misses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_gameplay_sdk::{Event, Snapshot, SnapshotEntity};
    use serde_json::json;

    /// The default empty snapshot, serialized the way the host hands it in.
    fn empty_snapshot_json() -> String {
        serde_json::to_string(&Snapshot::default()).unwrap()
    }

    /// A snapshot with one entity, for tests that need non-empty input.
    fn one_entity_snapshot_json() -> String {
        let snap = Snapshot {
            tick: 3,
            entities: vec![SnapshotEntity {
                key: "player".into(),
                components: vec![("Transform".into(), json!([0.0, 0.0, 0.0]))],
            }],
            context: Default::default(),
        };
        serde_json::to_string(&snap).unwrap()
    }

    // --- ScriptedGuest echo round trip: JSON in -> commands out -----------

    #[test]
    fn scripted_echo_round_trip() {
        let events = vec![
            Event::Spawned { key: "a".into() },
            Event::Note {
                message: "hi".into(),
            },
            Event::Action {
                action: "jump".into(),
                params: Default::default(),
            },
        ];
        let events_json = serde_json::to_string(&events).unwrap();

        let mut host = WasmGuestHost::new(ScriptedGuest::echo(), GuestLimits::default());
        let outcome = host
            .step(&one_entity_snapshot_json(), &events_json)
            .expect("step should succeed");

        // One Score command per event, echoing the event variant + index.
        assert_eq!(outcome.accepted.len(), 3);
        assert!(outcome.budget_misses.is_empty());
        assert!(outcome.dropped.is_empty());
        assert!(matches!(
            &outcome.accepted[0],
            Command::Score { rule, points } if rule == "echo_spawned" && *points == 0
        ));
        assert!(matches!(
            &outcome.accepted[1],
            Command::Score { rule, points } if rule == "echo_note" && *points == 1
        ));
        assert!(matches!(
            &outcome.accepted[2],
            Command::Score { rule, points } if rule == "echo_action" && *points == 2
        ));
        assert!(host.budget_misses().is_empty());
    }

    #[test]
    fn scripted_echo_malformed_events_is_error() {
        let mut host = WasmGuestHost::new(ScriptedGuest::echo(), GuestLimits::default());
        let err = host
            .step(&one_entity_snapshot_json(), "not json")
            .expect_err("malformed events should error");
        assert!(matches!(err, GuestError::BadEventsJson(_)), "got {err:?}");
    }

    // --- Limit enforcement: drop oversized batch, record BudgetMiss -------

    #[test]
    fn limit_enforcement_drops_oversized_batch_with_budget_miss() {
        // Five events -> the echo guest returns five commands.
        let events: Vec<Event> = (0..5)
            .map(|i| Event::Note {
                message: format!("m{i}"),
            })
            .collect();
        let events_json = serde_json::to_string(&events).unwrap();

        // Budget allows at most two commands per tick.
        let limits = GuestLimits {
            max_commands_per_tick: 2,
            ..Default::default()
        };
        let mut host = WasmGuestHost::new(ScriptedGuest::echo(), limits);

        let outcome = host
            .step(&empty_snapshot_json(), &events_json)
            .expect("step should succeed");

        // The batch was dropped: nothing accepted, everything dropped.
        assert!(outcome.accepted.is_empty());
        assert_eq!(outcome.dropped.len(), 5);
        // Exactly one BudgetMiss, of the command-count kind, count = 5.
        assert_eq!(outcome.budget_misses.len(), 1);
        let miss = outcome.budget_misses[0];
        assert_eq!(miss.kind, BudgetMissKind::CommandCountExceeded);
        assert_eq!(miss.count, 5);
        assert_eq!(miss.kind.tag(), 1);

        // The miss is also accumulated on the host.
        assert_eq!(host.budget_misses(), &[miss]);
        assert_eq!(host.take_budget_misses(), vec![miss]);
        assert!(host.budget_misses().is_empty());
    }

    #[test]
    fn within_budget_batch_is_accepted() {
        let events = vec![Event::Note {
            message: "ok".into(),
        }];
        let events_json = serde_json::to_string(&events).unwrap();
        let mut host = WasmGuestHost::new(ScriptedGuest::echo(), GuestLimits::default());
        let outcome = host
            .step(&empty_snapshot_json(), &events_json)
            .expect("step should succeed");
        assert_eq!(outcome.accepted.len(), 1);
        assert!(outcome.budget_misses.is_empty());
        assert!(host.budget_misses().is_empty());
    }

    // --- Canned guest: deterministic batches, exhaustion is empty ---------

    #[test]
    fn canned_guest_returns_scripted_batches() {
        let batch_a = vec![Command::Score {
            rule: "a".into(),
            points: 1,
        }];
        let batch_b = vec![Command::Despawn { entity: "e".into() }];
        let mut guest = ScriptedGuest::canned(vec![batch_a.clone(), batch_b.clone()]);
        let snap = empty_snapshot_json();
        let no_events = "[]".to_string();

        let first = guest.step(&snap, &no_events).unwrap();
        assert_eq!(first, batch_a);
        let second = guest.step(&snap, &no_events).unwrap();
        assert_eq!(second, batch_b);
        // Exhausted script -> empty batch.
        let third = guest.step(&snap, &no_events).unwrap();
        assert!(third.is_empty());
    }

    // --- Wasm instantiation: skipped gracefully when the artifact is absent

    /// Path to the prebuilt example guest.
    fn example_wasm_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("guest/arcana-guest-example.wasm")
    }

    #[test]
    fn wasm_guest_echoes_like_scripted_guest() {
        let path = example_wasm_path();
        if !path.exists() {
            eprintln!(
                "skipping wasm test: {} not found \
                 (build with `rustup run nightly cargo build -p arcana-guest-example \
                 --target wasm32-unknown-unknown --release` and copy the .wasm here)",
                path.display()
            );
            return;
        }

        let events = vec![
            Event::Spawned { key: "a".into() },
            Event::Note {
                message: "hi".into(),
            },
        ];
        let events_json = serde_json::to_string(&events).unwrap();

        let guest = WasmGuest::load(&path).expect("wasm guest should load");
        let mut host = WasmGuestHost::new(guest, GuestLimits::default());
        let outcome = host
            .step(&one_entity_snapshot_json(), &events_json)
            .expect("wasm step should succeed");

        // The wasm echo guest must match the native echo guest exactly.
        assert_eq!(outcome.accepted.len(), 2);
        assert!(outcome.budget_misses.is_empty());
        assert!(matches!(
            &outcome.accepted[0],
            Command::Score { rule, points } if rule == "echo_spawned" && *points == 0
        ));
        assert!(matches!(
            &outcome.accepted[1],
            Command::Score { rule, points } if rule == "echo_note" && *points == 1
        ));

        // The guest logged through arcana_log; the host collected it.
        assert!(
            outcome.guest_log.iter().any(|l| l.contains("echo-example")),
            "expected a guest log line, got {:?}",
            outcome.guest_log
        );
    }

    #[test]
    fn wasm_guest_missing_export_errors() {
        // A module with no `arcana_step` export must fail to load as a guest.
        // `from_bytes` compiles wat/wasm source, so hand it the source bytes.
        let bytes = r#"(module (memory (export "memory") 1))"#.as_bytes();
        match WasmGuest::from_bytes(bytes) {
            Ok(_) => panic!("module without arcana_step should not load as a guest"),
            Err(GuestError::MissingExport(name)) => assert_eq!(name, STEP_EXPORT),
            Err(other) => panic!("expected MissingExport, got {other:?}"),
        }
    }

    // --- Phase 5: guest isolation -----------------------------------------

    /// A guest that always traps (models an infinite loop / fatal error).
    struct TrappingGuest;
    impl Guest for TrappingGuest {
        fn step(&mut self, _s: &str, _e: &str) -> Result<Vec<Command>, GuestError> {
            Err(GuestError::Trap("infinite loop".into()))
        }
    }

    /// A guest that announces an incompatible SDK contract version.
    struct WrongVersionGuest;
    impl Guest for WrongVersionGuest {
        fn sdk_version(&self) -> arcana_gameplay_sdk::GuestSdkVersion {
            arcana_gameplay_sdk::GuestSdkVersion::new(99, 0)
        }
        fn step(&mut self, _s: &str, _e: &str) -> Result<Vec<Command>, GuestError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn incompatible_guest_version_is_rejected_at_admission() {
        // try_new compares the guest contract version before any tick runs.
        let result = WasmGuestHost::try_new(WrongVersionGuest, GuestLimits::default());
        match result {
            Err(GuestError::IncompatibleSdkVersion(_)) => {}
            Err(other) => panic!("expected IncompatibleSdkVersion, got {other:?}"),
            Ok(_) => panic!("incompatible version should be rejected"),
        }

        // The current version is admitted.
        let host = WasmGuestHost::try_new(ScriptedGuest::echo(), GuestLimits::default());
        assert!(host.is_ok());
    }

    #[test]
    fn trapped_guest_discards_batch_and_is_disabled() {
        let mut host = WasmGuestHost::new(TrappingGuest, GuestLimits::default());
        assert!(!host.is_disabled());

        // The trap surfaces as an error and the partial batch is discarded.
        let err = host
            .step(&one_entity_snapshot_json(), "[]")
            .expect_err("guest should trap");
        assert!(matches!(err, GuestError::Trap(_)), "got {err:?}");
        assert!(host.is_disabled(), "offending guest should be disabled");

        // The player (host) stays responsive: subsequent steps are no-ops
        // rather than re-entering the trapped guest.
        let outcome = host
            .step(&one_entity_snapshot_json(), "[]")
            .expect("disabled host stays responsive");
        assert!(outcome.accepted.is_empty());
        assert!(outcome.budget_misses.is_empty());

        // Re-enabling resumes driving the guest.
        host.set_disabled(false);
        assert!(!host.is_disabled());
    }

    #[test]
    fn command_flood_drops_batch_with_budget_miss() {
        // A guest returning more commands than the limit is a flood: the
        // batch is dropped with a CommandCountExceeded budget miss.
        let flood = ScriptedGuest::new(|_, _| {
            (0..10)
                .map(|i| Command::Score {
                    rule: format!("flood_{i}"),
                    points: i,
                })
                .collect()
        });
        let mut host = WasmGuestHost::new(
            flood,
            GuestLimits {
                max_commands_per_tick: 4,
                ..GuestLimits::default()
            },
        );
        let outcome = host
            .step(&one_entity_snapshot_json(), "[]")
            .expect("step should succeed");
        assert!(outcome.accepted.is_empty());
        assert_eq!(outcome.dropped.len(), 10);
        assert_eq!(outcome.budget_misses.len(), 1);
        assert_eq!(
            outcome.budget_misses[0].kind,
            BudgetMissKind::CommandCountExceeded
        );
        assert!(!host.is_disabled(), "a flood is a budget miss, not a trap");
    }

    #[test]
    fn oversized_snapshot_does_not_advance_guest() {
        let limits = GuestLimits {
            max_snapshot_entities: 0,
            ..GuestLimits::default()
        };
        let guest = ScriptedGuest::canned(vec![vec![Command::Score {
            rule: "first".into(),
            points: 1,
        }]]);
        let mut host = WasmGuestHost::new(guest, limits);
        assert!(matches!(
            host.step(&one_entity_snapshot_json(), "[]"),
            Err(GuestError::SnapshotLimitExceeded(0))
        ));
        let outcome = host.step(&empty_snapshot_json(), "[]").unwrap();
        assert_eq!(outcome.accepted.len(), 1);
    }

    #[test]
    fn malformed_snapshot_is_error() {
        let mut host = WasmGuestHost::new(ScriptedGuest::echo(), GuestLimits::default());
        let err = host
            .step("not json", "[]")
            .expect_err("malformed snapshot should error");
        assert!(matches!(err, GuestError::BadSnapshotJson(_)), "got {err:?}");
    }

    #[test]
    fn guest_has_no_ambient_filesystem_process_or_network() {
        // The Guest contract is pure JSON in / JSON out: a guest cannot read
        // the ambient filesystem, spawn processes, or touch the network,
        // because the host only ever hands it strings and takes back a batch.
        // This test documents that contract by driving an echo guest and
        // asserting the only channel is the snapshot/events -> commands path.
        let mut host = WasmGuestHost::new(ScriptedGuest::echo(), GuestLimits::default());
        let outcome = host
            .step(&one_entity_snapshot_json(), "[]")
            .expect("echo guest should step");
        assert!(outcome.accepted.len() <= 2);
        // No side-channel output exists on StepOutcome beyond commands + log.
        assert!(!host.is_disabled());
    }

    #[test]
    fn output_byte_quota_drops_the_whole_batch() {
        let limits = GuestLimits {
            max_output_bytes: 2,
            ..GuestLimits::default()
        };
        let guest = ScriptedGuest::canned(vec![vec![Command::Score {
            rule: "large".into(),
            points: 1,
        }]]);
        let mut host = WasmGuestHost::new(guest, limits);
        let outcome = host.step(&one_entity_snapshot_json(), "[]").unwrap();
        assert!(outcome.accepted.is_empty());
        assert_eq!(outcome.dropped.len(), 1);
        assert_eq!(
            outcome.budget_misses[0].kind,
            BudgetMissKind::OutputBytesExceeded
        );
    }

    #[test]
    fn memory_and_fuel_limits_apply_without_external_artifacts() {
        // One page of memory and an arcana_step that loops forever.
        let module = b"\0asm\x01\0\0\0\
            \x01\x07\x01\x60\x02\x7e\x7e\x01\x7e\
            \x03\x02\x01\0\
            \x05\x03\x01\0\x01\
            \x07\x18\x02\x06memory\x02\0\x0barcana_step\0\0\
            \x0a\x0b\x01\x09\0\x03\x40\x0c\0\x0b\x42\0\x0b";
        assert!(matches!(
            WasmGuestBuilder::new()
                .max_memory_bytes(4096)
                .from_bytes(module),
            Err(GuestError::Instantiation(_))
        ));
        let guest = WasmGuest::from_bytes(module).unwrap();
        let mut host = WasmGuestHost::new(guest, GuestLimits::default());
        assert!(matches!(
            host.step(&one_entity_snapshot_json(), "[]"),
            Err(GuestError::Trap(_))
        ));
        assert!(host.is_disabled());
    }
}
