//! Native-vs-WASM gameplay measurement harness (Phase 4).
//!
//! This crate builds **one gameplay crate against a small SDK with native and
//! WASM adapters** and shares the rule source and test vectors between them:
//!
//! - The gameplay rules are expressed **once** as pure functions of
//!   [`Snapshot`] + [`Event`] ([`checkpoint_step`] and [`agent_step`], both
//!   reachable through [`workload_step`]). The same source runs natively via
//!   [`WorkloadRules`] (a direct [`GameplaySdk`] impl) and through the
//!   compiled Wasmtime guest loaded by [`run_workload`]. Nothing in the rules
//!   depends on Bevy, the OS or a provider —
//!   time arrives as `snapshot.tick`, randomness as a seeded context value,
//!   and events as the [`Event`] vector the host supplies.
//! - Two workloads are implemented identically for both adapters:
//!   [`WorkloadKind::Checkpoint`] (entities crossing checkpoints on a race
//!   track) and [`WorkloadKind::ManyAgent`] (N agents each deciding per tick).
//! - The shared, deterministic test vectors for both workloads are generated
//!   once per [`WorkloadSpec`] by [`Scenario`] and replayed through all three
//!   run modes.
//!
//! # Comparing the three adapters
//!
//! [`run_workload`] executes the *same* scenario three ways — [`RunMode::Native`]
//! (direct call), [`RunMode::PerEntityGuest`] (one guest step per entity) and
//! [`RunMode::BatchedGuest`] (one guest step per tick for all entities) — and
//! [`compare_runs`] / [`compare_command_lists`] assert identical or equivalent
//! outputs across the three.
//!
//! # Measurement
//!
//! [`MeasurementPlan`] + [`measure`] run optimized-build-style repeated ticks
//! at increasing entity counts and report, per entity count: median/p95/p99
//! CPU time per tick, guest execution time, host-call count, bytes copied,
//! peak memory (advisory) and output-mismatch counts. Cold adapter
//! construction is timed separately ([`MeasurementReport::cold_load`]) from
//! steady-state tick samples, so compilation/loading never hides in the
//! frame-time numbers.
//!
//! # Performance contract
//!
//! [`PerformanceContract`] models the game/server budgets (p95 CPU budget,
//! separate server budget, max p95 regression versus native) and
//! [`check_contract`] verifies that the batched-guest p95 stays within budget
//! versus native for the reference race. GPU time is reported separately via
//! [`GpuAdvisory`] so a GPU bottleneck cannot hide a CPU regression.
//!
//! # Determinism
//!
//! Every workload is a pure function of seeded inputs (splitmix64/FNV hashing
//! in [`seeded`] and [`key_hash`]); no wall-clock or thread-count dependence
//! enters the *outputs*. Timings are measured but tests only assert
//! structure, ordering, equivalence and generous bounds, so they never flake
//! on slow machines. Run `cargo test -p arcana-gameplay-bench --release` for
//! optimized-build timings; [`build_profile`] reports which profile produced
//! a [`MeasurementReport`].

use arcana_gameplay_sdk::{Command, Event, GameplaySdk, Snapshot, SnapshotEntity, Value};

#[cfg(target_arch = "wasm32")]
mod guest;

#[cfg(not(target_arch = "wasm32"))]
pub use host::*;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Errors the harness can return.
#[derive(Debug, thiserror::Error)]
#[cfg(not(target_arch = "wasm32"))]
pub enum HarnessError {
    /// A workload spec or measurement plan was degenerate (zero entities,
    /// zero ticks, empty entity-count list, zero repeats, ...).
    #[error("invalid workload spec: {0}")]
    InvalidSpec(String),
    /// A guest step failed.
    #[error("guest step failed at tick {tick}: {source}")]
    GuestStep {
        /// The tick whose guest step failed.
        tick: u64,
        /// The underlying guest error.
        #[source]
        source: arcana_wasm_host::GuestError,
    },
    /// The compiled guest could not be instantiated.
    #[error("benchmark guest could not start: {0}")]
    GuestLoad(#[source] arcana_wasm_host::GuestError),
}

// ---------------------------------------------------------------------------
// Workload specification
// ---------------------------------------------------------------------------

/// Which shared gameplay workload to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkloadKind {
    /// Checkpoint scoring: entities move along a track and score when they
    /// cross checkpoints; crossing the finish line despawns them.
    Checkpoint,
    /// Heavier many-agent decision workload: N agents, each deciding an
    /// intent per tick from a seeded candidate evaluation.
    ManyAgent,
}

impl WorkloadKind {
    /// A stable, human-readable label for the workload.
    pub fn label(self) -> &'static str {
        match self {
            WorkloadKind::Checkpoint => "checkpoint",
            WorkloadKind::ManyAgent => "many-agent",
        }
    }
}

/// Fully describes one workload run: which rules, how many entities, how many
/// ticks, and the seed for all deterministic inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(not(target_arch = "wasm32"))]
pub struct WorkloadSpec {
    /// Which workload to run.
    pub kind: WorkloadKind,
    /// Number of entities in the scenario (>= 1).
    pub entity_count: usize,
    /// Number of ticks to simulate (>= 1).
    pub ticks: u64,
    /// Seed for all deterministic inputs (positions, speeds, noise, boosts).
    pub seed: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl WorkloadSpec {
    /// Build a spec, rejecting degenerate sizes.
    pub fn new(
        kind: WorkloadKind,
        entity_count: usize,
        ticks: u64,
        seed: u64,
    ) -> Result<Self, HarnessError> {
        if entity_count == 0 {
            return Err(HarnessError::InvalidSpec(
                "entity_count must be at least 1".to_string(),
            ));
        }
        if ticks == 0 {
            return Err(HarnessError::InvalidSpec(
                "ticks must be at least 1".to_string(),
            ));
        }
        Ok(Self {
            kind,
            entity_count,
            ticks,
            seed,
        })
    }

    /// The reference race used by the performance contract: 32 racers over
    /// 80 ticks on the checkpoint workload.
    pub fn reference() -> Self {
        Self {
            kind: WorkloadKind::Checkpoint,
            entity_count: 32,
            ticks: 80,
            seed: 0x4C09,
        }
    }
}

// ---------------------------------------------------------------------------
// Deterministic input helpers (the "seeded randomness through the host" seam)
// ---------------------------------------------------------------------------

/// Distance between checkpoints on the reference track, in metres.
pub const CHECKPOINT_SPACING_M: f64 = 50.0;
/// Length of the reference track, in metres.
pub const TRACK_LENGTH_M: f64 = 500.0;

/// The intents the many-agent workload can decide between.
pub const AGENT_INTENTS: [&str; 8] = [
    "advance", "flank", "hold", "retreat", "scan", "dash", "focus", "regroup",
];

/// Candidate direction for each intent (unit-ish; `hold` is zero-length).
const AGENT_DIRECTIONS: [[f64; 2]; 8] = [
    [1.0, 0.0],
    [0.7, 0.7],
    [0.0, 0.0],
    [-1.0, 0.0],
    [0.0, 1.0],
    [1.0, 0.3],
    [0.3, 1.0],
    [-0.7, 0.7],
];

/// Energy cost of each intent candidate.
const AGENT_COSTS: [f64; 8] = [0.2, 0.3, 0.0, 0.4, 0.1, 0.6, 0.2, 0.3];

/// splitmix64 finalizer — the single source of deterministic mixing.
fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Deterministically fold a list of u64 parts (seed, entity, tick, ...) into
/// one mixed value. Pure: same parts always yield the same output.
fn seeded(parts: &[u64]) -> u64 {
    let mut acc = 0x9E37_79B9_7F4A_7C15u64;
    for &p in parts {
        acc = splitmix64(acc ^ p);
    }
    acc
}

/// FNV-1a hash of an entity key, so per-entity noise is stable across runs.
fn key_hash(key: &str) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}

/// Read a u64 from snapshot context, defaulting to 0.
fn context_u64(snapshot: &Snapshot, key: &str) -> u64 {
    snapshot
        .context
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// True when `event` is an `Action` named `action` targeting `key`.
fn is_action_for(event: &Event, action: &str, key: &str) -> bool {
    match event {
        Event::Action { action: a, params } => {
            a == action && params.get("entity").and_then(Value::as_str) == Some(key)
        }
        _ => false,
    }
}

/// The entity key an event targets, if any.
fn event_entity_key(event: &Event) -> Option<&str> {
    match event {
        Event::Action { params, .. } => params.get("entity").and_then(Value::as_str),
        Event::Spawned { key } => Some(key.as_str()),
        Event::Despawned { key } => Some(key.as_str()),
        Event::Note { .. } => None,
    }
}

// ---------------------------------------------------------------------------
// The shared rule source (expressed ONCE, run by every adapter)
// ---------------------------------------------------------------------------

/// Checkpoint scoring rule.
///
/// For each entity with `Position` and `PrevPosition` components: crossing
/// into segment `k` (position `k * checkpoint_spacing`) emits
/// `Score { rule: "checkpoint_k", points }` plus a `LastCheckpoint`
/// component update; crossing the `track_length` finish line emits a
/// `finish` score and a `Despawn`; a `boost` action event for the entity
/// marks it `Boosted`. Points are `100 + 10k + seeded jitter`, fully
/// determined by the context seed.
pub fn checkpoint_step(snapshot: &Snapshot, events: &[Event]) -> Vec<Command> {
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

/// Many-agent decision rule.
///
/// For each entity with a `decide` action event this tick: evaluate every
/// candidate intent (alignment of its `Position` with the candidate
/// direction, seeded noise, and an energy-cost penalty scaled by `Energy`),
/// pick the best (ties go to the lowest index), emit an `Intent` component
/// update and a `decision` score. Pure: identical inputs always yield the
/// same choice.
pub fn agent_step(snapshot: &Snapshot, events: &[Event]) -> Vec<Command> {
    let seed = context_u64(snapshot, "seed");
    let mut out = Vec::new();
    for entity in &snapshot.entities {
        if !events
            .iter()
            .any(|e| is_action_for(e, "decide", &entity.key))
        {
            continue;
        }
        let pos = match entity.component("Position").and_then(Value::as_array) {
            Some(arr) if arr.len() >= 2 => [
                arr[0].as_f64().unwrap_or(0.0),
                arr[1].as_f64().unwrap_or(0.0),
            ],
            _ => [0.0, 0.0],
        };
        let energy = entity
            .component("Energy")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let kh = key_hash(&entity.key);
        let pos_norm = (pos[0] * pos[0] + pos[1] * pos[1]).sqrt();
        let mut best_score = f64::NEG_INFINITY;
        let mut best_intent = 0usize;
        for (c, &dir) in AGENT_DIRECTIONS.iter().enumerate() {
            let dir_norm = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
            let alignment = (pos[0] * dir[0] + pos[1] * dir[1]) / ((pos_norm * dir_norm) + 1e-9);
            let noise = (seeded(&[seed, snapshot.tick, kh, c as u64, 0xA9]) % 1000) as f64 / 1000.0;
            let energy_factor = (energy as f64 / 100.0).clamp(0.0, 1.0);
            let score = 0.7 * alignment + 0.3 * noise - AGENT_COSTS[c] * (1.0 - energy_factor);
            if score > best_score {
                best_score = score;
                best_intent = c;
            }
        }
        out.push(Command::SetComponent {
            entity: entity.key.clone(),
            kind: "Intent".to_string(),
            value: Value::from(AGENT_INTENTS[best_intent]),
        });
        out.push(Command::Score {
            rule: "decision".to_string(),
            points: (best_score * 1000.0) as i64,
        });
    }
    out
}

/// Dispatch to the shared rule source for `kind`. This is the single entry
/// point both the native adapter and the guest adapter call.
pub fn workload_step(kind: WorkloadKind, snapshot: &Snapshot, events: &[Event]) -> Vec<Command> {
    match kind {
        WorkloadKind::Checkpoint => checkpoint_step(snapshot, events),
        WorkloadKind::ManyAgent => agent_step(snapshot, events),
    }
}

/// Native adapter: a direct [`GameplaySdk`] impl over the shared rule source.
///
/// No guest boundary, no serialization — this is the "keep the native
/// simulation unchanged" baseline the guest paths are compared against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkloadRules {
    kind: WorkloadKind,
}

impl WorkloadRules {
    /// Build native rules for `kind`.
    pub fn new(kind: WorkloadKind) -> Self {
        Self { kind }
    }
}

impl GameplaySdk for WorkloadRules {
    fn name(&self) -> &'static str {
        "arcana-bench-workload"
    }

    fn step(&self, snapshot: &Snapshot, events: &[Event]) -> Vec<Command> {
        workload_step(self.kind, snapshot, events)
    }
}

// ---------------------------------------------------------------------------
// Shared test vectors
// ---------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
mod host {
    use super::*;
    use std::time::{Duration, Instant};

    use arcana_gameplay_sdk::{check_quotas, GuestLimits};
    use arcana_wasm_host::{GuestError, WasmGuest, WasmGuestBuilder};
    use serde::Serialize;

    /// One tick of shared inputs: the snapshot and events the host would hand a
    /// guest (and that the native adapter receives directly).
    #[derive(Debug, Clone, PartialEq, Serialize)]
    pub struct TickInputs {
        /// The bounded snapshot for this tick.
        pub snapshot: Snapshot,
        /// The events for this tick.
        pub events: Vec<Event>,
    }

    /// Deterministic test vectors for one [`WorkloadSpec`], generated once and
    /// replayed by every run mode — this is the "share the rule source and test
    /// vectors" box: the vectors are the single input contract for native,
    /// per-entity and batched runs.
    #[derive(Debug, Clone)]
    pub struct Scenario {
        spec: WorkloadSpec,
        inputs: Vec<TickInputs>,
    }

    impl Scenario {
        /// Generate the shared vectors for `spec`.
        pub fn new(spec: &WorkloadSpec) -> Result<Self, HarnessError> {
            if spec.entity_count == 0 {
                return Err(HarnessError::InvalidSpec(
                    "entity_count must be at least 1".to_string(),
                ));
            }
            if spec.ticks == 0 {
                return Err(HarnessError::InvalidSpec(
                    "ticks must be at least 1".to_string(),
                ));
            }
            let inputs = match spec.kind {
                WorkloadKind::Checkpoint => checkpoint_vectors(spec),
                WorkloadKind::ManyAgent => agent_vectors(spec),
            };
            Ok(Self {
                spec: *spec,
                inputs,
            })
        }

        /// The spec these vectors were generated for.
        pub fn spec(&self) -> &WorkloadSpec {
            &self.spec
        }

        /// The shared vectors, one per tick, in tick order.
        pub fn inputs(&self) -> &[TickInputs] {
            &self.inputs
        }
    }

    /// Checkpoint vectors: entities accelerate along the track from seeded
    /// speeds; `PrevPosition` is always the previous tick's `Position`; occasional
    /// `boost` action events arrive through the host.
    fn checkpoint_vectors(spec: &WorkloadSpec) -> Vec<TickInputs> {
        let n = spec.entity_count;
        let speeds: Vec<f64> = (0..n)
            .map(|i| 6.0 + (seeded(&[spec.seed, i as u64, 0x005C_0003]) % 700) as f64 / 100.0)
            .collect();
        let mut positions = vec![0.0f64; n];
        let mut prev = vec![0.0f64; n];
        let mut inputs = Vec::with_capacity(spec.ticks as usize);
        for tick in 0..spec.ticks {
            if tick > 0 {
                prev = positions.clone();
                for (p, &s) in positions.iter_mut().zip(&speeds) {
                    *p += s;
                }
            }
            let entities: Vec<SnapshotEntity> = (0..n)
                .map(|i| SnapshotEntity {
                    key: format!("racer-{i}"),
                    components: vec![
                        ("Position".to_string(), Value::from(positions[i])),
                        ("PrevPosition".to_string(), Value::from(prev[i])),
                        ("Speed".to_string(), Value::from(speeds[i])),
                    ],
                })
                .collect();
            let events: Vec<Event> = (0..n)
                .filter(|&i| seeded(&[spec.seed, i as u64, tick, 0x000B_0057]).is_multiple_of(29))
                .map(|i| {
                    let mut params = serde_json::Map::new();
                    params.insert("entity".to_string(), Value::from(format!("racer-{i}")));
                    params.insert("tick".to_string(), Value::from(tick));
                    Event::Action {
                        action: "boost".to_string(),
                        params,
                    }
                })
                .collect();
            let mut context = serde_json::Map::new();
            context.insert("seed".to_string(), Value::from(spec.seed));
            context.insert(
                "checkpoint_spacing".to_string(),
                Value::from(CHECKPOINT_SPACING_M),
            );
            context.insert("track_length".to_string(), Value::from(TRACK_LENGTH_M));
            inputs.push(TickInputs {
                snapshot: Snapshot {
                    tick,
                    entities,
                    context,
                },
                events,
            });
        }
        inputs
    }

    /// Many-agent vectors: N agents at seeded start positions; every agent gets a
    /// `decide` event every tick; `Energy` varies per agent per tick (seeded).
    fn agent_vectors(spec: &WorkloadSpec) -> Vec<TickInputs> {
        let n = spec.entity_count;
        let starts: Vec<[f64; 2]> = (0..n)
            .map(|i| {
                [
                    (seeded(&[spec.seed, i as u64, 0x0005_7AA1]) % 2000) as f64 / 200.0,
                    (seeded(&[spec.seed, i as u64, 0x0007_A5B2]) % 2000) as f64 / 200.0,
                ]
            })
            .collect();
        let mut inputs = Vec::with_capacity(spec.ticks as usize);
        for tick in 0..spec.ticks {
            let entities: Vec<SnapshotEntity> = (0..n)
                .map(|i| {
                    let energy = 10 + (seeded(&[spec.seed, i as u64, tick, 0x4E]) % 90);
                    SnapshotEntity {
                        key: format!("agent-{i}"),
                        components: vec![
                            (
                                "Position".to_string(),
                                serde_json::json!([starts[i][0], starts[i][1]]),
                            ),
                            ("Energy".to_string(), Value::from(energy as i64)),
                        ],
                    }
                })
                .collect();
            let events: Vec<Event> = (0..n)
                .map(|i| {
                    let mut params = serde_json::Map::new();
                    params.insert("entity".to_string(), Value::from(format!("agent-{i}")));
                    params.insert("tick".to_string(), Value::from(tick));
                    Event::Action {
                        action: "decide".to_string(),
                        params,
                    }
                })
                .collect();
            let mut context = serde_json::Map::new();
            context.insert("seed".to_string(), Value::from(spec.seed));
            inputs.push(TickInputs {
                snapshot: Snapshot {
                    tick,
                    entities,
                    context,
                },
                events,
            });
        }
        inputs
    }

    // ---------------------------------------------------------------------------
    // Running a workload: native, per-entity guest, batched guest
    // ---------------------------------------------------------------------------

    /// How a workload is executed.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum RunMode {
        /// Direct native call — no guest boundary, no serialization.
        Native,
        /// One guest step per entity per tick (the per-entity adapter).
        PerEntityGuest,
        /// One guest step per tick for all entities (the batched adapter).
        BatchedGuest,
    }

    /// The result of running a workload in one mode.
    #[derive(Debug, Clone)]
    pub struct RunOutput {
        /// The mode that produced this output.
        pub mode: RunMode,
        /// The workload that was run.
        pub workload: WorkloadKind,
        /// Entities per tick.
        pub entity_count: usize,
        /// Ticks run.
        pub ticks: u64,
        /// Commands produced per tick, in tick order. For per-entity runs, the
        /// entity batches are concatenated in snapshot entity order.
        pub per_tick_commands: Vec<Vec<Command>>,
        /// Guest-boundary step calls made (0 for [`RunMode::Native`]).
        pub host_call_count: u64,
        /// Bytes serialized across the guest boundary (0 for native): snapshot +
        /// events in, accepted commands out.
        pub bytes_copied: u64,
        /// Budget misses recorded by the host across all guest steps.
        pub budget_misses: u64,
        /// Total CPU frame time per tick (the whole tick body, including
        /// serialization for guest modes).
        pub per_tick_cpu: Vec<Duration>,
        /// Time inside the step call itself per tick (rule execution; for
        /// per-entity runs, the sum across that tick's per-entity steps).
        pub guest_exec_cpu: Vec<Duration>,
    }

    fn guest() -> Result<WasmGuest, HarnessError> {
        WasmGuestBuilder::new()
            .from_bytes(include_bytes!("../fixtures/workloads.wasm"))
            .map_err(HarnessError::GuestLoad)
    }

    fn guest_step(
        guest: &mut WasmGuest,
        kind: WorkloadKind,
        mut snapshot: Snapshot,
        events: &[Event],
    ) -> Result<(Vec<Command>, u64, Duration, u64), HarnessError> {
        let tick = snapshot.tick;
        let limits = GuestLimits::default();
        if snapshot.entities.len() > limits.max_snapshot_entities as usize {
            return Err(HarnessError::GuestStep {
                tick,
                source: GuestError::SnapshotLimitExceeded(limits.max_snapshot_entities),
            });
        }
        snapshot.context.insert(
            "benchmark_workload".into(),
            Value::from(match kind {
                WorkloadKind::Checkpoint => "checkpoint",
                WorkloadKind::ManyAgent => "many_agent",
            }),
        );
        let (mut commands, metrics) = guest
            .step_measured(&json_string(&snapshot), &json_string(events))
            .map_err(|source| HarnessError::GuestStep { tick, source })?;
        let missed = check_quotas(&commands, &limits).is_err();
        if missed {
            commands.clear();
        }
        Ok((
            commands,
            (metrics.input_bytes + metrics.output_bytes) as u64,
            metrics.execution_wall,
            u64::from(missed),
        ))
    }

    /// Serialize `value` to JSON, or an empty string on failure (never happens
    /// for SDK types, but keeps library code unwrap-free).
    fn json_string<T: Serialize + ?Sized>(value: &T) -> String {
        serde_json::to_string(value).unwrap_or_default()
    }

    /// Run `spec` in `mode` over its shared test vectors.
    pub fn run_workload(mode: RunMode, spec: &WorkloadSpec) -> Result<RunOutput, HarnessError> {
        let scenario = Scenario::new(spec)?;
        let inputs = scenario.inputs();
        let mut per_tick_commands: Vec<Vec<Command>> = Vec::with_capacity(inputs.len());
        let mut per_tick_cpu: Vec<Duration> = Vec::with_capacity(inputs.len());
        let mut guest_exec_cpu: Vec<Duration> = Vec::with_capacity(inputs.len());
        let mut host_call_count = 0u64;
        let mut bytes_copied = 0u64;
        let mut budget_misses = 0u64;

        match mode {
            RunMode::Native => {
                let rules = WorkloadRules::new(spec.kind);
                for input in inputs {
                    let total_start = Instant::now();
                    let exec_start = Instant::now();
                    let commands = rules.step(&input.snapshot, &input.events);
                    let exec = exec_start.elapsed();
                    let total = total_start.elapsed();
                    per_tick_commands.push(commands);
                    per_tick_cpu.push(total);
                    guest_exec_cpu.push(exec);
                }
            }
            RunMode::BatchedGuest => {
                let mut guest = guest()?;
                for input in inputs {
                    let total_start = Instant::now();
                    let (commands, bytes, exec, misses) =
                        guest_step(&mut guest, spec.kind, input.snapshot.clone(), &input.events)?;
                    let total = total_start.elapsed();
                    host_call_count += 1;
                    bytes_copied += bytes;
                    budget_misses += misses;
                    per_tick_commands.push(commands);
                    per_tick_cpu.push(total);
                    guest_exec_cpu.push(exec);
                }
            }
            RunMode::PerEntityGuest => {
                let mut guest = guest()?;
                for input in inputs {
                    let total_start = Instant::now();
                    let mut tick_commands = Vec::new();
                    let mut tick_exec = Duration::ZERO;
                    for entity in &input.snapshot.entities {
                        let single = Snapshot {
                            tick: input.snapshot.tick,
                            entities: vec![entity.clone()],
                            context: input.snapshot.context.clone(),
                        };
                        let filtered: Vec<Event> = input
                            .events
                            .iter()
                            .filter(|e| event_entity_key(e) == Some(entity.key.as_str()))
                            .cloned()
                            .collect();
                        let (commands, bytes, exec, misses) =
                            guest_step(&mut guest, spec.kind, single, &filtered)?;
                        tick_exec += exec;
                        host_call_count += 1;
                        bytes_copied += bytes;
                        budget_misses += misses;
                        tick_commands.extend(commands);
                    }
                    per_tick_commands.push(tick_commands);
                    per_tick_cpu.push(total_start.elapsed());
                    guest_exec_cpu.push(tick_exec);
                }
            }
        }

        Ok(RunOutput {
            mode,
            workload: spec.kind,
            entity_count: spec.entity_count,
            ticks: spec.ticks,
            per_tick_commands,
            host_call_count,
            bytes_copied,
            budget_misses,
            per_tick_cpu,
            guest_exec_cpu,
        })
    }

    // ---------------------------------------------------------------------------
    // Output comparison
    // ---------------------------------------------------------------------------

    /// How two sets of per-tick command batches compare.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct OutputComparison {
        /// True when tick counts match and every tick's batch is *identical*
        /// (same commands, same order).
        pub identical: bool,
        /// True when tick counts match and every tick's batch is *equivalent*
        /// (same commands as a multiset, order may differ).
        pub equivalent: bool,
        /// Number of ticks whose batches differ (for a single-list comparison,
        /// 0 or 1).
        pub mismatched_ticks: usize,
        /// Total commands across both sides.
        pub total_commands: usize,
    }

    /// Render commands to JSON strings and sort, for multiset comparison.
    fn sorted_command_json(commands: &[Command]) -> Vec<String> {
        let mut rendered: Vec<String> = commands.iter().map(json_string).collect();
        rendered.sort();
        rendered
    }

    /// Compare two command batches: identity first, multiset equivalence second.
    pub fn compare_command_lists(a: &[Command], b: &[Command]) -> OutputComparison {
        let identical = a == b;
        let equivalent = identical || sorted_command_json(a) == sorted_command_json(b);
        OutputComparison {
            identical,
            equivalent,
            mismatched_ticks: if identical { 0 } else { 1 },
            total_commands: a.len() + b.len(),
        }
    }

    /// Compare two runs tick-by-tick. A tick-count mismatch makes both `identical`
    /// and `equivalent` false.
    pub fn compare_runs(a: &[Vec<Command>], b: &[Vec<Command>]) -> OutputComparison {
        let mut identical = a.len() == b.len();
        let mut equivalent = identical;
        let mut mismatched_ticks = a.len().abs_diff(b.len());
        let total_commands = a.iter().chain(b).map(Vec::len).sum();
        for (x, y) in a.iter().zip(b.iter()) {
            if x != y {
                mismatched_ticks += 1;
                identical = false;
            }
            if sorted_command_json(x) != sorted_command_json(y) {
                equivalent = false;
            }
        }
        OutputComparison {
            identical,
            equivalent,
            mismatched_ticks,
            total_commands,
        }
    }

    // ---------------------------------------------------------------------------
    // Percentiles and per-run statistics
    // ---------------------------------------------------------------------------

    /// median/p95/p99 (plus min/max) over a sample set.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Percentiles {
        /// Smallest sample.
        pub min: Duration,
        /// Nearest-rank median.
        pub median: Duration,
        /// Nearest-rank 95th percentile.
        pub p95: Duration,
        /// Nearest-rank 99th percentile.
        pub p99: Duration,
        /// Largest sample.
        pub max: Duration,
        /// Number of samples.
        pub samples: usize,
    }

    /// Nearest-rank quantile over a *sorted* sample slice.
    fn quantile(sorted: &[Duration], q: f64) -> Duration {
        let n = sorted.len();
        let rank = ((q * n as f64).ceil() as usize).clamp(1, n);
        sorted[rank - 1]
    }

    impl Percentiles {
        /// Compute percentiles over `samples` (sorted internally). An empty
        /// sample set yields all-zero percentiles with `samples == 0`.
        pub fn from_samples(mut samples: Vec<Duration>) -> Self {
            if samples.is_empty() {
                return Self {
                    min: Duration::ZERO,
                    median: Duration::ZERO,
                    p95: Duration::ZERO,
                    p99: Duration::ZERO,
                    max: Duration::ZERO,
                    samples: 0,
                };
            }
            samples.sort();
            let n = samples.len();
            Self {
                min: samples[0],
                median: quantile(&samples, 0.50),
                p95: quantile(&samples, 0.95),
                p99: quantile(&samples, 0.99),
                max: samples[n - 1],
                samples: n,
            }
        }
    }

    /// Aggregate statistics for one run mode at one entity count.
    #[derive(Debug, Clone)]
    pub struct TickStats {
        /// Ticks sampled (pooled across repeats for measurement runs).
        pub ticks: u64,
        /// Guest-boundary step calls (0 for native).
        pub host_calls: u64,
        /// Bytes copied across the guest boundary (0 for native).
        pub bytes_copied: u64,
        /// Budget misses recorded by the host.
        pub budget_misses: u64,
        /// Ticks whose output mismatched the native reference.
        pub output_mismatches: u64,
        /// median/p95/p99 CPU frame time per tick.
        pub cpu_per_tick: Percentiles,
        /// median/p95/p99 guest (rule) execution time per tick.
        pub guest_exec_per_tick: Percentiles,
        /// Total CPU time across all sampled ticks.
        pub total_cpu: Duration,
        /// Mean CPU time per tick.
        pub mean_cpu_per_tick: Duration,
    }

    impl TickStats {
        /// Build stats from a single [`RunOutput`].
        pub fn from_run(output: &RunOutput) -> Self {
            Self::from_timed_runs(
                output.host_call_count,
                output.bytes_copied,
                output.budget_misses,
                0,
                output.per_tick_cpu.clone(),
                output.guest_exec_cpu.clone(),
            )
        }

        /// Build stats from pooled samples (e.g. several repeated runs).
        ///
        /// `ticks` is derived from `cpu_samples.len()`; pass the pooled per-tick
        /// CPU samples and the matching guest-exec samples.
        pub fn from_timed_runs(
            host_calls: u64,
            bytes_copied: u64,
            budget_misses: u64,
            output_mismatches: u64,
            cpu_samples: Vec<Duration>,
            guest_exec_samples: Vec<Duration>,
        ) -> Self {
            let ticks = cpu_samples.len() as u64;
            let total_cpu: Duration = cpu_samples.iter().sum();
            let mean_cpu_per_tick = if ticks > 0 {
                total_cpu / ticks as u32
            } else {
                Duration::ZERO
            };
            Self {
                ticks,
                host_calls,
                bytes_copied,
                budget_misses,
                output_mismatches,
                cpu_per_tick: Percentiles::from_samples(cpu_samples),
                guest_exec_per_tick: Percentiles::from_samples(guest_exec_samples),
                total_cpu,
                mean_cpu_per_tick,
            }
        }
    }

    // ---------------------------------------------------------------------------
    // Measurement: repeated runs at increasing entity counts
    // ---------------------------------------------------------------------------

    /// A measurement plan: which workload, at which increasing entity counts,
    /// with how many ticks and repeats.
    #[derive(Debug, Clone)]
    pub struct MeasurementPlan {
        /// The workload to measure.
        pub workload: WorkloadKind,
        /// Entity counts to measure (conventionally ascending; each is run
        /// independently).
        pub entity_counts: Vec<usize>,
        /// Ticks per run.
        pub ticks: u64,
        /// Repeated runs per entity count (samples are pooled; outputs are
        /// compared against the first native run's outputs).
        pub repeats: usize,
        /// Seed for all deterministic inputs.
        pub seed: u64,
    }

    impl MeasurementPlan {
        /// The reference race plan: the checkpoint workload at increasing entity
        /// counts, with enough repeats for stable percentiles.
        pub fn reference() -> Self {
            Self {
                workload: WorkloadKind::Checkpoint,
                entity_counts: vec![8, 32, 128],
                ticks: 80,
                repeats: 3,
                seed: 0x4C09,
            }
        }
    }

    /// Measurement results for one entity count.
    #[derive(Debug, Clone)]
    pub struct EntityCountReport {
        /// Entities per tick.
        pub entity_count: usize,
        /// Ticks per run (stats pool `repeats` runs, so sample counts are
        /// `ticks * repeats`).
        pub ticks: u64,
        /// Repeated runs pooled into the stats.
        pub repeats: usize,
        /// Native baseline stats.
        pub native: TickStats,
        /// Batched-guest stats (one guest step per tick).
        pub batched_guest: TickStats,
        /// Per-entity-guest stats (one guest step per entity per tick).
        pub per_entity_guest: TickStats,
    }

    /// Full measurement report for a plan.
    #[derive(Debug, Clone)]
    pub struct MeasurementReport {
        /// The workload measured.
        pub workload: WorkloadKind,
        /// Repeats pooled per entity count.
        pub repeats: usize,
        /// The build profile that produced these numbers (`"debug"` or
        /// `"optimized"`); see [`build_profile`].
        pub build_profile: &'static str,
        /// Cold adapter construction time (guest/host setup), kept separate from
        /// steady-state tick samples so compilation/loading never hides in frame
        /// time. This includes Wasmtime module compilation and instantiation.
        pub cold_load: Duration,
        /// Advisory peak memory (RSS high-water mark on Linux; 0 elsewhere or
        /// headless).
        pub peak_memory_bytes: u64,
        /// Advisory GPU time. The harness is headless, so this is zero; a real
        /// renderer reports it here so a GPU bottleneck cannot hide a CPU
        /// regression.
        pub gpu_time_advisory: Duration,
        /// Per-entity-count results, in plan order.
        pub results: Vec<EntityCountReport>,
    }

    /// The build profile this crate was compiled under.
    pub fn build_profile() -> &'static str {
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "optimized"
        }
    }

    /// Path to the prebuilt example guest wasm shipped with the host crate.
    pub fn example_guest_wasm_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../wasm-host/guest/arcana-guest-example.wasm")
    }

    #[cfg(target_os = "linux")]
    fn peak_memory_bytes() -> u64 {
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("VmHWM:") {
                    if let Some(kb) = rest.split_whitespace().next() {
                        if let Ok(kb) = kb.parse::<u64>() {
                            return kb.saturating_mul(1024);
                        }
                    }
                    break;
                }
            }
        }
        0
    }

    #[cfg(not(target_os = "linux"))]
    fn peak_memory_bytes() -> u64 {
        0
    }

    /// Execute a measurement plan: cold adapter load (timed separately), then
    /// repeated native/batched/per-entity runs at each entity count, pooling
    /// samples and counting output mismatches against the native reference.
    pub fn measure(plan: &MeasurementPlan) -> Result<MeasurementReport, HarnessError> {
        if plan.entity_counts.is_empty() {
            return Err(HarnessError::InvalidSpec(
                "entity_counts must not be empty".to_string(),
            ));
        }
        if plan.repeats == 0 {
            return Err(HarnessError::InvalidSpec(
                "repeats must be at least 1".to_string(),
            ));
        }
        // Validate the smallest spec up front so degenerate inputs fail fast.
        let smallest = plan.entity_counts.iter().copied().min().ok_or_else(|| {
            HarnessError::InvalidSpec("entity_counts must not be empty".to_string())
        })?;
        WorkloadSpec::new(plan.workload, smallest, plan.ticks, plan.seed)?;

        // Compile and instantiate separately from steady-state samples.
        let cold_start = Instant::now();
        let cold_guest = guest()?;
        let cold_load = cold_start.elapsed();
        drop(cold_guest);

        let mut results = Vec::with_capacity(plan.entity_counts.len());
        for &entity_count in &plan.entity_counts {
            let spec = WorkloadSpec::new(plan.workload, entity_count, plan.ticks, plan.seed)?;
            let mut native_cpu: Vec<Duration> = Vec::new();
            let mut native_exec: Vec<Duration> = Vec::new();
            let mut batched_cpu: Vec<Duration> = Vec::new();
            let mut batched_exec: Vec<Duration> = Vec::new();
            let mut per_entity_cpu: Vec<Duration> = Vec::new();
            let mut per_entity_exec: Vec<Duration> = Vec::new();
            let mut batched_calls = 0u64;
            let mut batched_bytes = 0u64;
            let mut batched_misses = 0u64;
            let mut batched_mismatches = 0u64;
            let mut per_entity_calls = 0u64;
            let mut per_entity_bytes = 0u64;
            let mut per_entity_misses = 0u64;
            let mut per_entity_mismatches = 0u64;
            let mut reference: Option<Vec<Vec<Command>>> = None;

            for _ in 0..plan.repeats {
                let native = run_workload(RunMode::Native, &spec)?;
                if reference.is_none() {
                    reference = Some(native.per_tick_commands.clone());
                }
                native_cpu.extend(native.per_tick_cpu);
                native_exec.extend(native.guest_exec_cpu);

                let batched = run_workload(RunMode::BatchedGuest, &spec)?;
                batched_cpu.extend(batched.per_tick_cpu);
                batched_exec.extend(batched.guest_exec_cpu);
                batched_calls += batched.host_call_count;
                batched_bytes += batched.bytes_copied;
                batched_misses += batched.budget_misses;
                if let Some(reference) = &reference {
                    batched_mismatches +=
                        compare_runs(&batched.per_tick_commands, reference).mismatched_ticks as u64;
                }

                let per_entity = run_workload(RunMode::PerEntityGuest, &spec)?;
                per_entity_cpu.extend(per_entity.per_tick_cpu);
                per_entity_exec.extend(per_entity.guest_exec_cpu);
                per_entity_calls += per_entity.host_call_count;
                per_entity_bytes += per_entity.bytes_copied;
                per_entity_misses += per_entity.budget_misses;
                if let Some(reference) = &reference {
                    per_entity_mismatches += compare_runs(&per_entity.per_tick_commands, reference)
                        .mismatched_ticks as u64;
                }
            }

            results.push(EntityCountReport {
                entity_count,
                ticks: plan.ticks,
                repeats: plan.repeats,
                native: TickStats::from_timed_runs(0, 0, 0, 0, native_cpu, native_exec),
                batched_guest: TickStats::from_timed_runs(
                    batched_calls,
                    batched_bytes,
                    batched_misses,
                    batched_mismatches,
                    batched_cpu,
                    batched_exec,
                ),
                per_entity_guest: TickStats::from_timed_runs(
                    per_entity_calls,
                    per_entity_bytes,
                    per_entity_misses,
                    per_entity_mismatches,
                    per_entity_cpu,
                    per_entity_exec,
                ),
            });
        }

        Ok(MeasurementReport {
            workload: plan.workload,
            repeats: plan.repeats,
            build_profile: build_profile(),
            cold_load,
            peak_memory_bytes: peak_memory_bytes(),
            gpu_time_advisory: Duration::ZERO,
            results,
        })
    }

    // ---------------------------------------------------------------------------
    // Performance contract
    // ---------------------------------------------------------------------------

    /// Advisory GPU-time report, kept separate from CPU measurements.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct GpuAdvisory {
        /// Measured GPU time (zero headless).
        pub time: Duration,
        /// The GPU budget.
        pub budget: Duration,
        /// Whether `time` exceeded `budget`.
        pub budget_exceeded: bool,
    }

    impl GpuAdvisory {
        /// Build an advisory from measured time and budget.
        pub fn new(time: Duration, budget: Duration) -> Self {
            Self {
                time,
                budget,
                budget_exceeded: time > budget,
            }
        }

        /// The headless advisory: no GPU work is measured, so time is zero and
        /// the budget is never exceeded.
        pub fn headless() -> Self {
            Self {
                time: Duration::ZERO,
                budget: Duration::ZERO,
                budget_exceeded: false,
            }
        }
    }

    /// The game/server performance contract.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct PerformanceContract {
        /// p95 CPU critical-path budget per frame (60 Hz client: 12 ms).
        pub p95_cpu_budget: Duration,
        /// p95 GPU execution budget per frame (advisory; 14 ms).
        pub p95_gpu_budget: Duration,
        /// Separate server budget: p95 CPU per tick for a headless/server run
        /// (33 ms ≈ 30 Hz server tick).
        pub server_p95_budget: Duration,
        /// Maximum allowed increase in p95 CPU critical-path time versus native
        /// for the reference race (1 ms).
        pub max_regression_vs_native: Duration,
    }

    impl Default for PerformanceContract {
        fn default() -> Self {
            Self {
                p95_cpu_budget: Duration::from_millis(12),
                p95_gpu_budget: Duration::from_millis(14),
                server_p95_budget: Duration::from_millis(33),
                max_regression_vs_native: Duration::from_millis(1),
            }
        }
    }

    /// The outcome of a contract check.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct ContractCheck {
        /// Native p95 CPU per tick.
        pub native_p95: Duration,
        /// Batched-guest p95 CPU per tick.
        pub batched_p95: Duration,
        /// `batched_p95 - native_p95` (saturating at zero).
        pub regression: Duration,
        /// Whether the batched-guest p95 stays within the CPU budget.
        pub p95_within_budget: bool,
        /// Whether the batched-guest p95 stays within the separate server budget.
        pub server_within_budget: bool,
        /// Whether the regression versus native stays within the allowed bound.
        pub regression_within: bool,
        /// The GPU advisory (reported separately; a breach fails the contract).
        pub gpu_advisory: GpuAdvisory,
        /// Whether every CPU/server/regression/GPU condition passed.
        pub passed: bool,
    }

    /// Check the performance contract for the reference race: batched-guest p95
    /// versus native, the CPU and server budgets, and the separate GPU advisory.
    pub fn check_contract(
        native: &TickStats,
        batched: &TickStats,
        gpu: GpuAdvisory,
        contract: &PerformanceContract,
    ) -> ContractCheck {
        let native_p95 = native.cpu_per_tick.p95;
        let batched_p95 = batched.cpu_per_tick.p95;
        let regression = batched_p95.saturating_sub(native_p95);
        let p95_within_budget = batched_p95 <= contract.p95_cpu_budget;
        let server_within_budget = batched_p95 <= contract.server_p95_budget;
        let regression_within = regression <= contract.max_regression_vs_native;
        let passed =
            p95_within_budget && server_within_budget && regression_within && !gpu.budget_exceeded;
        ContractCheck {
            native_p95,
            batched_p95,
            regression,
            p95_within_budget,
            server_within_budget,
            regression_within,
            gpu_advisory: gpu,
            passed,
        }
    }

    // ---------------------------------------------------------------------------
    // Tests
    // ---------------------------------------------------------------------------

    #[cfg(test)]
    mod tests {
        use super::*;
        use arcana_wasm_host::{ScriptedGuest, WasmGuestHost};

        const TEST_SEED: u64 = 0xBEEF;

        fn small_spec(kind: WorkloadKind) -> WorkloadSpec {
            WorkloadSpec::new(kind, 4, 12, TEST_SEED).unwrap()
        }

        fn entity_with(key: &str, components: Vec<(&str, Value)>) -> SnapshotEntity {
            SnapshotEntity {
                key: key.to_string(),
                components: components
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect(),
            }
        }

        // -- 1. Shared rule source and test vectors ----------------------------

        #[test]
        fn shared_test_vectors_are_deterministic() {
            for kind in [WorkloadKind::Checkpoint, WorkloadKind::ManyAgent] {
                let spec = small_spec(kind);
                let a = Scenario::new(&spec).unwrap();
                let b = Scenario::new(&spec).unwrap();
                // Vectors serialize identically across constructions.
                assert_eq!(json_string(a.inputs()), json_string(b.inputs()));
                // Native runs over them are deterministic.
                let r1 = run_workload(RunMode::Native, &spec).unwrap();
                let r2 = run_workload(RunMode::Native, &spec).unwrap();
                assert_eq!(r1.per_tick_commands, r2.per_tick_commands);
                // Batched guest runs are deterministic too.
                let g1 = run_workload(RunMode::BatchedGuest, &spec).unwrap();
                let g2 = run_workload(RunMode::BatchedGuest, &spec).unwrap();
                assert_eq!(g1.per_tick_commands, g2.per_tick_commands);
            }
        }

        #[test]
        fn scenario_vectors_match_the_workload_spec() {
            let spec = WorkloadSpec::new(WorkloadKind::Checkpoint, 6, 9, TEST_SEED).unwrap();
            let scenario = Scenario::new(&spec).unwrap();
            let inputs = scenario.inputs();
            assert_eq!(inputs.len(), 9);
            assert_eq!(scenario.spec(), &spec);
            for (i, input) in inputs.iter().enumerate() {
                assert_eq!(input.snapshot.tick, i as u64);
                assert_eq!(input.snapshot.entities.len(), 6);
                assert_eq!(
                    input.snapshot.context.get("seed").and_then(Value::as_u64),
                    Some(TEST_SEED)
                );
            }
            // Invariant: PrevPosition at tick t equals Position at tick t - 1.
            for pair in inputs.windows(2) {
                let prev_positions: Vec<f64> = pair[0]
                    .snapshot
                    .entities
                    .iter()
                    .map(|e| e.component("Position").and_then(Value::as_f64).unwrap())
                    .collect();
                let cur_prev: Vec<f64> = pair[1]
                    .snapshot
                    .entities
                    .iter()
                    .map(|e| e.component("PrevPosition").and_then(Value::as_f64).unwrap())
                    .collect();
                assert_eq!(prev_positions, cur_prev);
            }
            // Many-agent vectors carry a decide event for every entity every tick.
            let agent_spec = WorkloadSpec::new(WorkloadKind::ManyAgent, 5, 4, TEST_SEED).unwrap();
            let agent_scenario = Scenario::new(&agent_spec).unwrap();
            for input in agent_scenario.inputs() {
                assert_eq!(input.events.len(), 5);
                assert!(input
                    .events
                    .iter()
                    .all(|e| matches!(e, Event::Action { action, .. } if action == "decide")));
            }
        }

        // -- 2. The two workloads ----------------------------------------------

        #[test]
        fn checkpoint_rule_scores_crossings_finishes_and_boosts() {
            let mut context = serde_json::Map::new();
            context.insert("seed".to_string(), Value::from(7u64));
            context.insert(
                "checkpoint_spacing".to_string(),
                Value::from(CHECKPOINT_SPACING_M),
            );
            context.insert("track_length".to_string(), Value::from(TRACK_LENGTH_M));
            let snapshot = Snapshot {
                tick: 5,
                entities: vec![
                    // Crosses into segment 1 (49 -> 51, spacing 50).
                    entity_with(
                        "racer-a",
                        vec![
                            ("Position", Value::from(51.0)),
                            ("PrevPosition", Value::from(49.0)),
                        ],
                    ),
                    // No crossing.
                    entity_with(
                        "racer-b",
                        vec![
                            ("Position", Value::from(10.5)),
                            ("PrevPosition", Value::from(10.0)),
                        ],
                    ),
                    // Crosses into segment 10 and the finish line (499 -> 501).
                    entity_with(
                        "racer-c",
                        vec![
                            ("Position", Value::from(501.0)),
                            ("PrevPosition", Value::from(499.0)),
                        ],
                    ),
                ],
                context,
            };
            let mut params = serde_json::Map::new();
            params.insert("entity".to_string(), Value::from("racer-a"));
            let events = vec![Event::Action {
                action: "boost".to_string(),
                params,
            }];

            let commands = checkpoint_step(&snapshot, &events);
            assert_eq!(commands.len(), 7);
            // racer-a: checkpoint_1 score, LastCheckpoint, Boosted.
            assert!(matches!(&commands[0], Command::Score { rule, points }
            if rule == "checkpoint_1" && (110..160).contains(points)));
            assert!(
                matches!(&commands[1], Command::SetComponent { entity, kind, value }
            if entity == "racer-a" && kind == "LastCheckpoint" && value.as_i64() == Some(1))
            );
            assert!(
                matches!(&commands[2], Command::SetComponent { entity, kind, value }
            if entity == "racer-a" && kind == "Boosted" && value.as_bool() == Some(true))
            );
            // racer-b contributes nothing.
            // racer-c: checkpoint_10 score, LastCheckpoint, finish, Despawn.
            assert!(matches!(&commands[3], Command::Score { rule, .. } if rule == "checkpoint_10"));
            assert!(
                matches!(&commands[4], Command::SetComponent { entity, kind, value }
            if entity == "racer-c" && kind == "LastCheckpoint" && value.as_i64() == Some(10))
            );
            assert!(matches!(&commands[5], Command::Score { rule, points }
            if rule == "finish" && *points == 1000));
            assert!(matches!(&commands[6], Command::Despawn { entity } if entity == "racer-c"));
        }

        #[test]
        fn many_agent_rule_is_pure_and_event_gated() {
            let mut context = serde_json::Map::new();
            context.insert("seed".to_string(), Value::from(TEST_SEED));
            let snapshot = Snapshot {
                tick: 2,
                entities: vec![
                    entity_with(
                        "agent-0",
                        vec![
                            ("Position", serde_json::json!([1.0, 2.0])),
                            ("Energy", Value::from(80i64)),
                        ],
                    ),
                    entity_with(
                        "agent-1",
                        vec![
                            ("Position", serde_json::json!([3.0, 0.5])),
                            ("Energy", Value::from(20i64)),
                        ],
                    ),
                ],
                context,
            };
            // No decide events -> no commands.
            assert!(agent_step(&snapshot, &[]).is_empty());
            // Decide for agent-0 only.
            let mut params = serde_json::Map::new();
            params.insert("entity".to_string(), Value::from("agent-0"));
            let events = vec![Event::Action {
                action: "decide".to_string(),
                params,
            }];
            let first = agent_step(&snapshot, &events);
            let second = agent_step(&snapshot, &events);
            // Pure: identical inputs always yield the same choice.
            assert_eq!(first, second);
            // agent-0 got Intent + decision score; agent-1 got nothing.
            assert_eq!(first.len(), 2);
            assert!(
                matches!(&first[0], Command::SetComponent { entity, kind, .. }
            if entity == "agent-0" && kind == "Intent")
            );
            assert!(matches!(&first[1], Command::Score { rule, .. } if rule == "decision"));
            // The chosen intent is one of the known intents.
            let intent = match &first[0] {
                Command::SetComponent { value, .. } => value.as_str().unwrap_or(""),
                _ => "",
            };
            assert!(AGENT_INTENTS.contains(&intent));
        }

        #[test]
        fn workload_rules_dispatch_to_the_shared_rule_source() {
            let mut context = serde_json::Map::new();
            context.insert("seed".to_string(), Value::from(TEST_SEED));
            let snapshot = Snapshot {
                tick: 1,
                entities: vec![entity_with(
                    "racer-0",
                    vec![
                        ("Position", Value::from(51.0)),
                        ("PrevPosition", Value::from(49.0)),
                    ],
                )],
                context,
            };
            let checkpoint_rules = WorkloadRules::new(WorkloadKind::Checkpoint);
            assert_eq!(checkpoint_rules.name(), "arcana-bench-workload");
            assert_eq!(
                checkpoint_rules.step(&snapshot, &[]),
                checkpoint_step(&snapshot, &[])
            );

            let agent_snapshot = Snapshot {
                tick: 1,
                entities: vec![entity_with(
                    "agent-0",
                    vec![
                        ("Position", serde_json::json!([1.0, 2.0])),
                        ("Energy", Value::from(50i64)),
                    ],
                )],
                context: snapshot.context.clone(),
            };
            let mut params = serde_json::Map::new();
            params.insert("entity".to_string(), Value::from("agent-0"));
            let events = vec![Event::Action {
                action: "decide".to_string(),
                params,
            }];
            let agent_rules = WorkloadRules::new(WorkloadKind::ManyAgent);
            assert_eq!(
                agent_rules.step(&agent_snapshot, &events),
                agent_step(&agent_snapshot, &events)
            );
        }

        // -- 3. Native vs per-entity vs batched --------------------------------

        #[test]
        fn native_per_entity_and_batched_guest_produce_identical_commands() {
            for kind in [WorkloadKind::Checkpoint, WorkloadKind::ManyAgent] {
                let spec = small_spec(kind);
                let native = run_workload(RunMode::Native, &spec).unwrap();
                let per_entity = run_workload(RunMode::PerEntityGuest, &spec).unwrap();
                let batched = run_workload(RunMode::BatchedGuest, &spec).unwrap();

                let cmp_batched =
                    compare_runs(&batched.per_tick_commands, &native.per_tick_commands);
                assert!(
                    cmp_batched.identical,
                    "{kind:?}: batched guest output differs from native"
                );
                assert_eq!(cmp_batched.mismatched_ticks, 0);

                let cmp_per_entity =
                    compare_runs(&per_entity.per_tick_commands, &native.per_tick_commands);
                assert!(
                    cmp_per_entity.identical,
                    "{kind:?}: per-entity guest output differs from native"
                );
                assert_eq!(cmp_per_entity.mismatched_ticks, 0);
            }
        }

        #[test]
        fn per_entity_mode_makes_one_host_call_per_entity_per_tick() {
            let spec = WorkloadSpec::new(WorkloadKind::Checkpoint, 5, 7, TEST_SEED).unwrap();
            let native = run_workload(RunMode::Native, &spec).unwrap();
            let per_entity = run_workload(RunMode::PerEntityGuest, &spec).unwrap();
            let batched = run_workload(RunMode::BatchedGuest, &spec).unwrap();

            // Native has no guest boundary at all.
            assert_eq!(native.host_call_count, 0);
            assert_eq!(native.bytes_copied, 0);
            // Batched: one guest step per tick. Per-entity: one per entity per tick.
            assert_eq!(batched.host_call_count, 7);
            assert_eq!(per_entity.host_call_count, 5 * 7);
            // Both guest modes copy bytes; per-entity repeats the snapshot wrapper
            // (and context) per entity, so it copies strictly more.
            assert!(batched.bytes_copied > 0);
            assert!(per_entity.bytes_copied > batched.bytes_copied);
            // Output shape.
            for out in [&native, &per_entity, &batched] {
                assert_eq!(out.ticks, 7);
                assert_eq!(out.entity_count, 5);
                assert_eq!(out.per_tick_cpu.len(), 7);
                assert_eq!(out.guest_exec_cpu.len(), 7);
                assert_eq!(out.per_tick_commands.len(), 7);
            }
            assert_eq!(native.mode, RunMode::Native);
            assert_eq!(per_entity.mode, RunMode::PerEntityGuest);
            assert_eq!(batched.mode, RunMode::BatchedGuest);
            assert_eq!(native.workload, WorkloadKind::Checkpoint);
        }

        #[test]
        fn output_comparison_flags_identity_and_multiset_equivalence() {
            let a = vec![
                Command::Score {
                    rule: "a".to_string(),
                    points: 1,
                },
                Command::Score {
                    rule: "b".to_string(),
                    points: 2,
                },
            ];
            let reordered = vec![a[1].clone(), a[0].clone()];
            let cmp = compare_command_lists(&a, &reordered);
            assert!(!cmp.identical);
            assert!(cmp.equivalent);
            assert_eq!(cmp.mismatched_ticks, 1);
            assert_eq!(cmp.total_commands, 4);

            let same = compare_command_lists(&a, &a);
            assert!(same.identical && same.equivalent && same.mismatched_ticks == 0);

            let runs_a = vec![a.clone(), vec![]];
            let runs_b = vec![a.clone(), a.clone()];
            let cmp_runs = compare_runs(&runs_a, &runs_b);
            assert!(!cmp_runs.identical);
            assert!(!cmp_runs.equivalent);
            assert_eq!(cmp_runs.mismatched_ticks, 1);

            let cmp_len = compare_runs(&runs_a, &runs_a);
            assert!(cmp_len.identical && cmp_len.equivalent);
            let cmp_short = compare_runs(&runs_a, &runs_a[..1]);
            assert!(!cmp_short.identical && !cmp_short.equivalent);
            assert_eq!(cmp_short.mismatched_ticks, 1);
            let missing = compare_runs(&[], &runs_b);
            assert_eq!(missing.mismatched_ticks, runs_b.len());
            assert_eq!(missing.total_commands, a.len() * 2);
        }

        // -- 4. Measurement at increasing entity counts -------------------------

        #[test]
        fn measurement_pools_repeated_runs_and_reports_consistent_stats() {
            let plan = MeasurementPlan {
                workload: WorkloadKind::ManyAgent,
                entity_counts: vec![2, 6],
                ticks: 10,
                repeats: 2,
                seed: TEST_SEED,
            };
            let report = measure(&plan).unwrap();
            assert_eq!(report.workload, WorkloadKind::ManyAgent);
            assert_eq!(report.repeats, plan.repeats);
            assert!(!report.build_profile.is_empty());
            assert_eq!(report.build_profile, build_profile());
            assert_eq!(report.gpu_time_advisory, Duration::ZERO);
            assert_eq!(report.results.len(), 2);
            let samples = (plan.ticks * plan.repeats as u64) as usize;
            for (i, result) in report.results.iter().enumerate() {
                let count = plan.entity_counts[i];
                assert_eq!(result.entity_count, count);
                assert_eq!(result.ticks, plan.ticks);
                assert_eq!(result.repeats, plan.repeats);
                for stats in [
                    &result.native,
                    &result.batched_guest,
                    &result.per_entity_guest,
                ] {
                    assert_eq!(stats.ticks, samples as u64);
                    assert_eq!(stats.cpu_per_tick.samples, samples);
                    assert_eq!(stats.guest_exec_per_tick.samples, samples);
                    let p = &stats.cpu_per_tick;
                    assert!(p.min <= p.median);
                    assert!(p.median <= p.p95);
                    assert!(p.p95 <= p.p99);
                    assert!(p.p99 <= p.max);
                }
                // Native has no guest boundary; guest modes do.
                assert_eq!(result.native.host_calls, 0);
                assert_eq!(result.native.bytes_copied, 0);
                assert_eq!(result.native.output_mismatches, 0);
                assert_eq!(result.batched_guest.host_calls, samples as u64);
                assert!(result.batched_guest.bytes_copied > 0);
                assert_eq!(result.per_entity_guest.host_calls, (samples * count) as u64);
                assert!(result.per_entity_guest.bytes_copied > result.batched_guest.bytes_copied);
                // Outputs matched the native reference on every pooled tick.
                assert_eq!(result.batched_guest.output_mismatches, 0);
                assert_eq!(result.per_entity_guest.output_mismatches, 0);
            }
            // Advisory peak memory is reported (high-water mark on Linux).
            if cfg!(target_os = "linux") {
                assert!(report.peak_memory_bytes > 0);
            }
        }

        #[test]
        fn increasing_entity_counts_scale_host_calls_and_bytes() {
            let plan = MeasurementPlan {
                workload: WorkloadKind::Checkpoint,
                entity_counts: vec![2, 8, 32],
                ticks: 6,
                repeats: 1,
                seed: TEST_SEED,
            };
            let report = measure(&plan).unwrap();
            assert_eq!(report.results.len(), 3);
            for (i, result) in report.results.iter().enumerate() {
                let count = plan.entity_counts[i];
                assert_eq!(result.entity_count, count);
                // Batched: one host call per tick per run. Per-entity: one per
                // entity per tick per run.
                assert_eq!(result.batched_guest.host_calls, plan.ticks);
                assert_eq!(
                    result.per_entity_guest.host_calls,
                    plan.ticks * count as u64
                );
                assert_eq!(result.batched_guest.output_mismatches, 0);
                assert_eq!(result.per_entity_guest.output_mismatches, 0);
                let p = &result.batched_guest.cpu_per_tick;
                assert!(p.min <= p.median && p.median <= p.p95 && p.p95 <= p.p99 && p.p99 <= p.max);
            }
            // Bytes copied grows strictly with entity count for both guest modes.
            let bytes: Vec<u64> = report
                .results
                .iter()
                .map(|r| r.batched_guest.bytes_copied)
                .collect();
            assert!(bytes[0] < bytes[1] && bytes[1] < bytes[2], "{bytes:?}");
            let pe_bytes: Vec<u64> = report
                .results
                .iter()
                .map(|r| r.per_entity_guest.bytes_copied)
                .collect();
            assert!(
                pe_bytes[0] < pe_bytes[1] && pe_bytes[1] < pe_bytes[2],
                "{pe_bytes:?}"
            );
        }

        // -- 5. Performance contract --------------------------------------------

        #[test]
        fn reference_race_contract_check_passes() {
            let spec = WorkloadSpec::reference();
            let repeats = 3;
            let mut native_cpu = Vec::new();
            let mut native_exec = Vec::new();
            let mut batched_cpu = Vec::new();
            let mut batched_exec = Vec::new();
            let mut batched_calls = 0u64;
            let mut batched_bytes = 0u64;
            let mut mismatches = 0u64;
            for _ in 0..repeats {
                let native = run_workload(RunMode::Native, &spec).unwrap();
                native_cpu.extend(native.per_tick_cpu);
                native_exec.extend(native.guest_exec_cpu);
                let batched = run_workload(RunMode::BatchedGuest, &spec).unwrap();
                batched_cpu.extend(batched.per_tick_cpu);
                batched_exec.extend(batched.guest_exec_cpu);
                batched_calls += batched.host_call_count;
                batched_bytes += batched.bytes_copied;
                mismatches += compare_runs(&batched.per_tick_commands, &native.per_tick_commands)
                    .mismatched_ticks as u64;
            }
            assert_eq!(mismatches, 0);
            assert_eq!(batched_calls, spec.ticks * repeats as u64);

            let native_stats = TickStats::from_timed_runs(0, 0, 0, 0, native_cpu, native_exec);
            let batched_stats = TickStats::from_timed_runs(
                batched_calls,
                batched_bytes,
                0,
                0,
                batched_cpu,
                batched_exec,
            );
            let contract = PerformanceContract::default();
            let check = check_contract(
                &native_stats,
                &batched_stats,
                GpuAdvisory::headless(),
                &contract,
            );
            assert!(
                check.passed,
                "contract failed: native p95 {:?}, batched p95 {:?}, regression {:?}, \
             p95_within_budget {} server_within_budget {} regression_within {}",
                check.native_p95,
                check.batched_p95,
                check.regression,
                check.p95_within_budget,
                check.server_within_budget,
                check.regression_within
            );
            // The reference-race rule: p95 increase versus native stays under 1 ms.
            assert!(check.regression <= Duration::from_millis(1));
            assert!(check.batched_p95 <= contract.p95_cpu_budget);
            assert!(check.batched_p95 <= contract.server_p95_budget);
            // GPU time is advisory and headless here.
            assert_eq!(check.gpu_advisory, GpuAdvisory::headless());
            assert!(!check.gpu_advisory.budget_exceeded);
        }

        #[test]
        fn contract_check_fails_when_regression_exceeds_budget() {
            let native = TickStats::from_timed_runs(
                0,
                0,
                0,
                0,
                vec![Duration::from_micros(1_000); 10],
                vec![],
            );
            let batched = TickStats::from_timed_runs(
                10,
                10,
                0,
                0,
                vec![Duration::from_millis(3); 10],
                vec![],
            );
            let check = check_contract(
                &native,
                &batched,
                GpuAdvisory::headless(),
                &PerformanceContract::default(),
            );
            assert_eq!(check.native_p95, Duration::from_millis(1));
            assert_eq!(check.batched_p95, Duration::from_millis(3));
            assert_eq!(check.regression, Duration::from_millis(2));
            assert!(check.p95_within_budget);
            assert!(check.server_within_budget);
            assert!(!check.regression_within);
            assert!(!check.passed);

            // A GPU bottleneck is reported separately and can fail the contract.
            let gpu_breach = GpuAdvisory::new(Duration::from_millis(20), Duration::from_millis(14));
            assert!(gpu_breach.budget_exceeded);
            let check_gpu = check_contract(
                &native,
                &batched,
                gpu_breach,
                &PerformanceContract::default(),
            );
            assert!(!check_gpu.passed);
            assert_eq!(check_gpu.gpu_advisory, gpu_breach);
        }

        // -- Real-WASM comparison (the shipped echo guest) ----------------------

        #[test]
        fn real_wasm_example_guest_matches_native_echo_guest() {
            let path = example_guest_wasm_path();
            let mut wasm_host =
                WasmGuestHost::from_wasm_file(&path, GuestLimits::default()).unwrap();
            let mut native_host = WasmGuestHost::new(ScriptedGuest::echo(), GuestLimits::default());
            let snapshot = Snapshot {
                tick: 1,
                entities: vec![entity_with("racer-1", vec![("Position", Value::from(1.0))])],
                context: serde_json::Map::new(),
            };
            let events = vec![
                Event::Spawned {
                    key: "racer-1".to_string(),
                },
                Event::Note {
                    message: "checkpoint".to_string(),
                },
            ];
            let snap_json = serde_json::to_string(&snapshot).unwrap();
            let events_json = serde_json::to_string(&events).unwrap();
            let wasm_outcome = wasm_host.step(&snap_json, &events_json).unwrap();
            let native_outcome = native_host.step(&snap_json, &events_json).unwrap();
            // The real WASM guest and the native echo double agree exactly.
            assert_eq!(wasm_outcome.accepted, native_outcome.accepted);
            assert_eq!(wasm_outcome.accepted.len(), 2);
            assert!(
                matches!(&wasm_outcome.accepted[0], Command::Score { rule, points }
            if rule == "echo_spawned" && *points == 0)
            );
            assert!(
                matches!(&wasm_outcome.accepted[1], Command::Score { rule, points }
            if rule == "echo_note" && *points == 1)
            );
        }

        // -- Error handling ------------------------------------------------------

        #[test]
        fn invalid_workload_specs_are_reported_as_errors() {
            assert!(matches!(
                WorkloadSpec::new(WorkloadKind::Checkpoint, 0, 10, 0),
                Err(HarnessError::InvalidSpec(_))
            ));
            assert!(matches!(
                WorkloadSpec::new(WorkloadKind::ManyAgent, 4, 0, 0),
                Err(HarnessError::InvalidSpec(_))
            ));
            let empty = MeasurementPlan {
                workload: WorkloadKind::Checkpoint,
                entity_counts: vec![],
                ticks: 5,
                repeats: 1,
                seed: 0,
            };
            assert!(matches!(
                measure(&empty).unwrap_err(),
                HarnessError::InvalidSpec(_)
            ));
            let no_repeats = MeasurementPlan {
                workload: WorkloadKind::Checkpoint,
                entity_counts: vec![4],
                ticks: 5,
                repeats: 0,
                seed: 0,
            };
            assert!(matches!(
                measure(&no_repeats).unwrap_err(),
                HarnessError::InvalidSpec(_)
            ));
        }
    }
}
