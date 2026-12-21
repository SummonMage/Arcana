//! Prompt-rule engine: governs when and how prompts (inference requests) may
//! be issued in the editor and in exported games, with fully recorded
//! responses for deterministic CI.
//!
//! # Design
//!
//! The workspace already has inference providers ([`arcana_inference`]) and a
//! MAGE bridge ([`arcana_mage_bridge`]); this crate sits between them and the
//! engine. A [`PromptRuleEngine`] owns the policy for issuing prompts:
//!
//! * **Limit overrides** — a global [`PromptLimit`] (max concurrent / max
//!   total prompts) can be overridden per rule via
//!   [`EngineConfig::overrides`]. Counters are global (every in-flight prompt
//!   counts); each rule's configured limit sets the cap its own prompts are
//!   checked against, so a rule may raise or lower the effective cap.
//! * **Final slot** — a sequence of prompts ends with a designated final
//!   prompt (e.g. a reserved cleanup/summary prompt), modeled explicitly by
//!   [`FinalSlotState`]: `Reserved` (may be issued) → `Issued` (the final
//!   prompt is in flight; the sequence is closed to further normal prompts)
//!   → `Closed` (the final prompt completed). The final prompt may only be
//!   issued while the engine is drained; if it fails, the slot returns to
//!   `Reserved` (the reservation is recovered, not leaked).
//! * **Repeated small spawns** — [`SmallSpawnPolicy`] bounds how large a
//!   single spawn may be. Many small spawns are accepted (subject to the
//!   limits); an over-large spawn is either split into several small chunks
//!   ([`SpawnOverflow::Split`]) or rejected outright
//!   ([`SpawnOverflow::Reject`]).
//! * **Delayed responses after reset** — [`PromptRuleEngine::reset`] retires
//!   in-flight prompts and bumps an internal generation; a response arriving
//!   for a retired handle is discarded and mutates nothing.
//! * **Provider failures** — recorded as a [`FailureRecord`] and in the
//!   action log without corrupting engine state.
//! * **Rejected requests leave the world unchanged** — a rejected
//!   [`PromptRuleEngine::submit`] returns `Err` and touches neither state nor
//!   action log.
//! * **Deterministic replay** — every valid action is appended to an action
//!   log ([`Action`]); [`PromptRuleEngine::replay`] rebuilds an engine whose
//!   state is identical to the original run's.
//! * **Peak-load profile** — [`peak_load_run`] drives a deterministic
//!   tick-based simulation under the engine's limits; [`PeakLoadProfile`]
//!   checks the run met its profile.
//! * **Context disclosure & cost** — [`ContextDisclosure`] says which project
//!   context leaves the machine for a prompt; [`CostEstimate`] gives the
//!   estimated cost for that context.
//! * **Resume from storage** — engine state serializes with serde; a fresh
//!   engine [`PromptRuleEngine::load`]ed from storage keeps in-flight prompts
//!   and their generation, so a response can be recorded without issuing
//!   another inference call.
//!
//! The engine is deliberately simple and synchronous: it never talks to a
//! provider itself. Callers submit requests, then feed responses (or
//! failures) back as providers finish — the same shape as polling
//! [`arcana_inference::InferenceProvider`].
//!
//! ```
//! use arcana_prompt_rules::{
//!     EngineConfig, PromptRequest, PromptRuleEngine,
//! };
//!
//! let mut engine = PromptRuleEngine::new(EngineConfig::default());
//! let request = PromptRequest { rule: "editor".into(), size: 1, is_final: false };
//! let handles = engine.submit(&request).unwrap();
//! assert_eq!(handles.len(), 1);
//! assert_eq!(engine.in_flight_count(), 1);
//! ```

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Limits and configuration
// ---------------------------------------------------------------------------

/// A global prompt limit: how many prompts may be in flight at once and how
/// many may ever be issued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptLimit {
    /// Maximum number of prompts in flight at the same time.
    pub max_concurrent: usize,
    /// Maximum number of prompts that may ever be issued (before a reset).
    pub max_total: usize,
}

/// What the engine does with a spawn larger than [`SmallSpawnPolicy::max_spawn_size`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SpawnOverflow {
    /// Split the spawn into several small prompts, each within the maximum.
    Split,
    /// Reject the whole spawn.
    Reject,
}

/// Policy for repeated small spawns: how large a single spawn may be and what
/// happens when a spawn exceeds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmallSpawnPolicy {
    /// Maximum units a single spawn may carry. A spawn within this bound is
    /// issued as one prompt; many such small spawns are accepted as long as
    /// the limits allow.
    pub max_spawn_size: usize,
    /// Behaviour for a spawn larger than [`Self::max_spawn_size`].
    pub overflow: SpawnOverflow,
}

impl Default for SmallSpawnPolicy {
    fn default() -> Self {
        Self {
            max_spawn_size: 8192,
            overflow: SpawnOverflow::Split,
        }
    }
}

/// Engine configuration: the global limit, per-rule overrides, and the
/// small-spawn policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineConfig {
    /// The global prompt limit.
    pub global: PromptLimit,
    /// Per-rule overrides. An entry replaces the global limit **entirely**
    /// (both fields) for prompts of that rule; the counters themselves stay
    /// global.
    pub overrides: BTreeMap<String, PromptLimit>,
    /// Policy for repeated small spawns.
    pub small_spawn: SmallSpawnPolicy,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            global: PromptLimit {
                max_concurrent: 4,
                max_total: 1000,
            },
            overrides: BTreeMap::new(),
            small_spawn: SmallSpawnPolicy::default(),
        }
    }
}

impl EngineConfig {
    /// The limit that governs prompts of `rule`: its override if present,
    /// otherwise [`Self::global`].
    pub fn limit_for(&self, rule: &str) -> PromptLimit {
        self.overrides.get(rule).copied().unwrap_or(self.global)
    }
}

// ---------------------------------------------------------------------------
// Requests, outcomes and records
// ---------------------------------------------------------------------------

/// One prompt request submitted to the engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PromptRequest {
    /// The rule whose limit governs this request (see
    /// [`EngineConfig::overrides`]).
    pub rule: String,
    /// Payload size in abstract units. Sizes above
    /// [`SmallSpawnPolicy::max_spawn_size`] are split or rejected per the
    /// policy.
    pub size: usize,
    /// Whether this request is the sequence's designated final prompt (e.g.
    /// a cleanup/summary prompt). See [`FinalSlotState`].
    pub is_final: bool,
}

/// The result of a prompt issued to a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PromptOutcome {
    /// The provider succeeded; `output` is its payload.
    Succeeded { output: serde_json::Value },
    /// The provider failed; `reason` describes the failure.
    Failed { reason: String },
}

/// What [`PromptRuleEngine::record_response`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseRecorded {
    /// The response was applied to an in-flight prompt; state and log were
    /// updated.
    Applied { handle: String },
    /// The response arrived after the engine was reset; it was discarded and
    /// nothing changed.
    Discarded { handle: String },
}

/// A prompt in flight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InFlight {
    /// Engine-assigned handle, e.g. `prompt-3`.
    pub handle: String,
    /// The rule the prompt was submitted under.
    pub rule: String,
    /// The generation at issue time; used to discard delayed responses.
    pub generation: u64,
    /// The prompt's size in units (a chunk size when split).
    pub size: usize,
    /// Whether this prompt is the sequence's final prompt.
    pub is_final: bool,
}

/// A handle retired by [`PromptRuleEngine::reset`]. Responses for retired
/// handles are discarded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetiredHandle {
    /// The retired handle.
    pub handle: String,
    /// The generation the prompt was issued in.
    pub generation: u64,
}

/// A recorded provider failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureRecord {
    /// The failed prompt's handle.
    pub handle: String,
    /// The rule the prompt was submitted under.
    pub rule: String,
    /// Why the provider failed.
    pub reason: String,
    /// The generation at issue time.
    pub generation: u64,
}

/// One valid action in the engine's log. Only valid (state-changing) actions
/// are logged; rejected requests are not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// A prompt (or one chunk of a split spawn) was issued.
    Issue {
        handle: String,
        request: PromptRequest,
    },
    /// A response (success or provider failure) was recorded for a handle.
    Response {
        handle: String,
        outcome: PromptOutcome,
    },
    /// The engine was reset; prior in-flight prompts were retired.
    Reset,
}

/// The state of the reserved final slot of a sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinalSlotState {
    /// The final prompt may be issued; the slot is reserved and unused.
    Reserved,
    /// The final prompt has been issued; the sequence is closed to further
    /// normal prompts.
    Issued,
    /// The final prompt completed; the sequence is complete.
    Closed,
}

/// The full engine state. Serializes for storage/resume and for comparing
/// replayed runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineState {
    /// Bumped by every [`PromptRuleEngine::reset`]; responses for prompts
    /// issued in older generations are discarded.
    pub generation: u64,
    /// Handle allocator counter (private to the engine; exposed for replay
    /// equality only).
    next_handle: u64,
    /// Total prompts ever issued in the current generation.
    pub issued_total: usize,
    /// Prompts currently in flight.
    pub in_flight: Vec<InFlight>,
    /// Handles retired by resets; their responses are discarded.
    pub retired: Vec<RetiredHandle>,
    /// Recorded provider failures.
    pub failures: Vec<FailureRecord>,
    /// The action log of valid actions.
    pub actions: Vec<Action>,
    /// State of the reserved final slot.
    pub final_slot: FinalSlotState,
}

impl EngineState {
    /// A fresh, empty state.
    fn new() -> Self {
        Self {
            generation: 0,
            next_handle: 0,
            issued_total: 0,
            in_flight: Vec::new(),
            retired: Vec::new(),
            failures: Vec::new(),
            actions: Vec::new(),
            final_slot: FinalSlotState::Reserved,
        }
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Errors the prompt-rule engine can return.
#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    /// The rule's concurrency cap is reached.
    #[error("rule {rule:?} is at its concurrency limit ({max_concurrent} in flight)")]
    ConcurrencyLimit { rule: String, max_concurrent: usize },
    /// The rule's total-prompt budget is exhausted.
    #[error("rule {rule:?} has exhausted its total limit ({max_total} prompts)")]
    TotalLimit { rule: String, max_total: usize },
    /// The spawn is larger than the small-spawn maximum and the policy is
    /// [`SpawnOverflow::Reject`].
    #[error("spawn size {size} exceeds the small-spawn maximum of {max_spawn_size}")]
    SpawnTooLarge { size: usize, max_spawn_size: usize },
    /// The final prompt was requested while other prompts are still in
    /// flight.
    #[error("final slot cannot be issued yet: {pending} prompt(s) still in flight")]
    FinalSlotBusy { pending: usize },
    /// The final slot is already issued or closed; reset to start a new
    /// sequence.
    #[error("final slot is unavailable (already issued or closed); reset to start a new sequence")]
    FinalSlotUnavailable,
    /// Normal prompts are no longer accepted: the sequence's final prompt has
    /// been issued.
    #[error("sequence is closed: the final prompt has been issued")]
    SequenceClosed,
    /// No in-flight (or retired) prompt carries this handle.
    #[error("unknown prompt handle: {0}")]
    UnknownHandle(String),
    /// The action log diverged from the engine's deterministic handle
    /// allocation during replay.
    #[error("action log diverged: expected handle {expected:?}, engine allocated {found:?}")]
    LogDesync { expected: String, found: String },
    /// Saved state could not be decoded.
    #[error("state could not be decoded: {0}")]
    State(#[from] serde_json::Error),
}

// ---------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------

/// The prompt-rule engine. See the [module docs](self) for the design.
///
/// Serializes with serde for storage/resume ([`Self::save`] / [`Self::load`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PromptRuleEngine {
    config: EngineConfig,
    state: EngineState,
}

impl PromptRuleEngine {
    /// Create an engine with the given configuration.
    pub fn new(config: EngineConfig) -> Self {
        Self {
            config,
            state: EngineState::new(),
        }
    }

    /// The engine's configuration.
    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// A snapshot of the full engine state (for replay comparison and
    /// storage).
    pub fn state(&self) -> &EngineState {
        &self.state
    }

    /// The action log of valid actions.
    pub fn actions(&self) -> &[Action] {
        &self.state.actions
    }

    /// Recorded provider failures.
    pub fn failures(&self) -> &[FailureRecord] {
        &self.state.failures
    }

    /// Prompts currently in flight.
    pub fn in_flight(&self) -> &[InFlight] {
        &self.state.in_flight
    }

    /// Number of prompts currently in flight.
    pub fn in_flight_count(&self) -> usize {
        self.state.in_flight.len()
    }

    /// Total prompts issued in the current generation.
    pub fn issued_total(&self) -> usize {
        self.state.issued_total
    }

    /// The state of the reserved final slot.
    pub fn final_slot(&self) -> FinalSlotState {
        self.state.final_slot
    }

    /// Submit a prompt request.
    ///
    /// Returns the handles of the issued prompt(s): one for a normal spawn,
    /// or several when an over-large spawn is split under
    /// [`SpawnOverflow::Split`]. On `Err` the engine state and action log are
    /// unchanged ("rejected requests leave the world unchanged").
    pub fn submit(&mut self, request: &PromptRequest) -> Result<Vec<String>, RuleError> {
        // Validate first; mutate only once every check passes, so a rejected
        // request leaves the world unchanged.
        let limit = self.config.limit_for(&request.rule);

        if request.is_final {
            self.check_final_submit(request, limit)?;
            let handle = self.alloc_handle();
            self.issue(handle.clone(), request);
            return Ok(vec![handle]);
        }

        // Normal prompts close the sequence once the final prompt is out.
        if self.state.final_slot != FinalSlotState::Reserved {
            return Err(RuleError::SequenceClosed);
        }

        let chunks = self.plan_chunks(request.size);
        if chunks.is_empty() {
            // Unreachable for size >= 0 (planning always yields >= 1 chunk),
            // kept for exhaustiveness without unwrap.
            return Err(RuleError::SpawnTooLarge {
                size: request.size,
                max_spawn_size: self.config.small_spawn.max_spawn_size,
            });
        }

        if self.state.in_flight.len() + chunks.len() > limit.max_concurrent {
            return Err(RuleError::ConcurrencyLimit {
                rule: request.rule.clone(),
                max_concurrent: limit.max_concurrent,
            });
        }
        if self.state.issued_total + chunks.len() > limit.max_total {
            return Err(RuleError::TotalLimit {
                rule: request.rule.clone(),
                max_total: limit.max_total,
            });
        }

        let mut handles = Vec::with_capacity(chunks.len());
        for size in chunks {
            let chunk = PromptRequest {
                rule: request.rule.clone(),
                size,
                is_final: false,
            };
            let handle = self.alloc_handle();
            self.issue(handle.clone(), &chunk);
            handles.push(handle);
        }
        Ok(handles)
    }

    /// Record a provider response for an in-flight prompt.
    ///
    /// A response for a handle retired by a previous [`Self::reset`] is
    /// discarded: the state and log are unchanged and the result is
    /// [`ResponseRecorded::Discarded`].
    pub fn record_response(
        &mut self,
        handle: &str,
        outcome: PromptOutcome,
    ) -> Result<ResponseRecorded, RuleError> {
        if let Some(pos) = self.state.in_flight.iter().position(|p| p.handle == handle) {
            let prompt = self.state.in_flight.remove(pos);
            let was_final = prompt.is_final;

            self.state.actions.push(Action::Response {
                handle: handle.to_string(),
                outcome: outcome.clone(),
            });

            match &outcome {
                PromptOutcome::Succeeded { .. } => {
                    if was_final {
                        self.state.final_slot = FinalSlotState::Closed;
                    }
                }
                PromptOutcome::Failed { reason } => {
                    self.state.failures.push(FailureRecord {
                        handle: handle.to_string(),
                        rule: prompt.rule.clone(),
                        reason: reason.clone(),
                        generation: prompt.generation,
                    });
                    if was_final {
                        // Recover the reservation: the final prompt may be
                        // re-issued.
                        self.state.final_slot = FinalSlotState::Reserved;
                    }
                }
            }

            Ok(ResponseRecorded::Applied {
                handle: handle.to_string(),
            })
        } else if self.state.retired.iter().any(|r| r.handle == handle) {
            Ok(ResponseRecorded::Discarded {
                handle: handle.to_string(),
            })
        } else {
            Err(RuleError::UnknownHandle(handle.to_string()))
        }
    }

    /// Reset the engine: retire in-flight prompts, clear counters and
    /// failures, recover the final slot, and bump the generation. The action
    /// log is kept (append-only history) and a [`Action::Reset`] is appended.
    pub fn reset(&mut self) {
        let retired: Vec<RetiredHandle> = self
            .state
            .in_flight
            .iter()
            .map(|p| RetiredHandle {
                handle: p.handle.clone(),
                generation: p.generation,
            })
            .collect();
        self.state.retired.extend(retired);
        self.state.in_flight.clear();
        self.state.issued_total = 0;
        self.state.failures.clear();
        self.state.generation += 1;
        self.state.final_slot = FinalSlotState::Reserved;
        self.state.actions.push(Action::Reset);
    }

    /// Serialize the full engine state (config + state) as JSON text, for
    /// storage/resume.
    pub fn save(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| String::new())
    }

    /// Rebuild an engine from [`Self::save`] output. In-flight prompts and
    /// the generation survive, so a response can be recorded after resume
    /// without issuing another inference call.
    pub fn load(text: &str) -> Result<Self, RuleError> {
        let engine: Self = serde_json::from_str(text)?;
        Ok(engine)
    }

    /// Replay a valid action log (as produced by [`Self::actions`]) against a
    /// fresh engine with `config`. The replayed engine's state is identical
    /// to the original run's ("valid actions must replay identically").
    pub fn replay(config: &EngineConfig, actions: &[Action]) -> Result<Self, RuleError> {
        let mut engine = Self::new(config.clone());
        for action in actions {
            match action {
                Action::Issue { handle, request } => {
                    let allocated = engine.alloc_handle();
                    if &allocated != handle {
                        return Err(RuleError::LogDesync {
                            expected: handle.clone(),
                            found: allocated,
                        });
                    }
                    engine.issue(allocated, request);
                }
                Action::Response { handle, outcome } => {
                    engine.record_response(handle, outcome.clone())?;
                }
                Action::Reset => engine.reset(),
            }
        }
        Ok(engine)
    }

    // -- internals ----------------------------------------------------------

    fn alloc_handle(&mut self) -> String {
        self.state.next_handle += 1;
        format!("prompt-{}", self.state.next_handle)
    }

    /// Issue one prompt (already validated), appending its action.
    fn issue(&mut self, handle: String, request: &PromptRequest) {
        self.state.in_flight.push(InFlight {
            handle: handle.clone(),
            rule: request.rule.clone(),
            generation: self.state.generation,
            size: request.size,
            is_final: request.is_final,
        });
        self.state.issued_total += 1;
        if request.is_final {
            self.state.final_slot = FinalSlotState::Issued;
        }
        self.state.actions.push(Action::Issue {
            handle,
            request: request.clone(),
        });
    }

    /// Validate a final-prompt submit against the final-slot state machine
    /// and the rule's limits.
    fn check_final_submit(
        &self,
        request: &PromptRequest,
        limit: PromptLimit,
    ) -> Result<(), RuleError> {
        match self.state.final_slot {
            FinalSlotState::Reserved => {}
            FinalSlotState::Issued | FinalSlotState::Closed => {
                return Err(RuleError::FinalSlotUnavailable)
            }
        }
        if !self.state.in_flight.is_empty() {
            return Err(RuleError::FinalSlotBusy {
                pending: self.state.in_flight.len(),
            });
        }
        if 1 > limit.max_concurrent {
            return Err(RuleError::ConcurrencyLimit {
                rule: request.rule.clone(),
                max_concurrent: limit.max_concurrent,
            });
        }
        if self.state.issued_total + 1 > limit.max_total {
            return Err(RuleError::TotalLimit {
                rule: request.rule.clone(),
                max_total: limit.max_total,
            });
        }
        Ok(())
    }

    /// Plan the chunk sizes for a spawn under the small-spawn policy.
    /// Returns an empty vec when the policy is [`SpawnOverflow::Reject`] and
    /// the spawn exceeds the maximum.
    fn plan_chunks(&self, size: usize) -> Vec<usize> {
        let max = self.config.small_spawn.max_spawn_size;
        if max == 0 || size <= max {
            // A zero-size spawn is a single (degenerate) prompt; so is any
            // spawn within the bound.
            return vec![size];
        }
        match self.config.small_spawn.overflow {
            SpawnOverflow::Reject => Vec::new(),
            SpawnOverflow::Split => {
                let n = size.div_ceil(max).max(1);
                let base = size / n;
                let rem = size % n;
                let mut chunks = Vec::with_capacity(n);
                for i in 0..n {
                    chunks.push(if i < rem { base + 1 } else { base });
                }
                chunks
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Peak-load simulation
// ---------------------------------------------------------------------------

/// A performance profile a peak-load run must meet.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PeakLoadProfile {
    /// Maximum concurrent prompts allowed at peak.
    pub max_concurrent: usize,
    /// Number of prompts the run must get through.
    pub total_prompts: usize,
    /// Maximum ticks the whole run may take.
    pub max_ticks: usize,
}

impl PeakLoadProfile {
    /// Whether `run` meets the profile.
    pub fn is_met(&self, run: &PeakLoadRun) -> bool {
        self.violations(run).is_empty()
    }

    /// The profile's violations, for diagnostics.
    pub fn violations(&self, run: &PeakLoadRun) -> Vec<String> {
        let mut out = Vec::new();
        if run.completed < self.total_prompts {
            out.push(format!(
                "completed {} of {} required prompts",
                run.completed, self.total_prompts
            ));
        }
        if run.peak_concurrent > self.max_concurrent {
            out.push(format!(
                "peak concurrency {} exceeds profile maximum {}",
                run.peak_concurrent, self.max_concurrent
            ));
        }
        if run.ticks > self.max_ticks {
            out.push(format!(
                "run took {} ticks, profile allows {}",
                run.ticks, self.max_ticks
            ));
        }
        out
    }
}

/// The result of driving a peak-load run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeakLoadRun {
    /// Prompts completed (responses applied).
    pub completed: usize,
    /// Highest number of prompts in flight observed.
    pub peak_concurrent: usize,
    /// Ticks the run took.
    pub ticks: usize,
}

/// Drive a deterministic peak-load run against `engine`.
///
/// Each tick: (1) submit queued requests FIFO while the engine accepts them
/// (head-of-line blocking on the first rejection), then (2) let the oldest
/// in-flight prompt complete. Intended for normal, small prompts; the run
/// ends when the queue is drained and nothing is in flight, or after a
/// deadlock guard trips.
pub fn peak_load_run(engine: &mut PromptRuleEngine, requests: &[PromptRequest]) -> PeakLoadRun {
    let mut run = PeakLoadRun {
        completed: 0,
        peak_concurrent: 0,
        ticks: 0,
    };
    let mut queue: VecDeque<&PromptRequest> = requests.iter().collect();
    let mut guard = 0usize;

    while (!queue.is_empty() || !engine.in_flight().is_empty()) && guard < 10_000 {
        guard += 1;
        run.ticks += 1;
        let mut progressed = false;

        // Phase 1: submit as many queued requests as the engine accepts.
        while let Some(request) = queue.front() {
            match engine.submit(request) {
                Ok(_) => {
                    queue.pop_front();
                    progressed = true;
                    run.peak_concurrent = run.peak_concurrent.max(engine.in_flight_count());
                }
                Err(_) => break, // head-of-line blocking
            }
        }

        // Phase 2: complete the oldest in-flight prompt (deterministic FIFO).
        if let Some(oldest) = engine.in_flight().first() {
            let handle = oldest.handle.clone();
            if let Ok(ResponseRecorded::Applied { .. }) = engine.record_response(
                &handle,
                PromptOutcome::Succeeded {
                    output: serde_json::Value::Null,
                },
            ) {
                run.completed += 1;
                progressed = true;
            }
        }

        if !progressed {
            break; // deadlock guard
        }
    }

    run
}

// ---------------------------------------------------------------------------
// Context disclosure and cost estimation
// ---------------------------------------------------------------------------

/// A named section of project context that may leave the machine for a
/// prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContextSection {
    /// The project manifest.
    Manifest,
    /// The current scene.
    Scene,
    /// Imported assets.
    Assets,
    /// Project scripts.
    Scripts,
    /// Engine logs.
    Logs,
}

impl ContextSection {
    /// Nominal prompt bytes this section contributes when disclosed. The
    /// values are fixed budget units so estimates are deterministic.
    pub fn nominal_bytes(self) -> usize {
        match self {
            ContextSection::Manifest => 512,
            ContextSection::Scene => 4096,
            ContextSection::Assets => 16_384,
            ContextSection::Scripts => 8192,
            ContextSection::Logs => 1024,
        }
    }
}

/// Which project context leaves the machine for a prompt.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContextDisclosure {
    /// The sections included in the prompt context.
    pub sections: BTreeSet<ContextSection>,
}

impl ContextDisclosure {
    /// A disclosure of `sections` (deduplicated and sorted).
    pub fn new(sections: impl IntoIterator<Item = ContextSection>) -> Self {
        Self {
            sections: sections.into_iter().collect(),
        }
    }

    /// Whether `section` leaves the machine.
    pub fn includes(&self, section: ContextSection) -> bool {
        self.sections.contains(&section)
    }

    /// The disclosed sections, sorted.
    pub fn disclosed(&self) -> Vec<ContextSection> {
        self.sections.iter().copied().collect()
    }

    /// A human-readable description of which context leaves the machine.
    pub fn describe(&self) -> String {
        if self.sections.is_empty() {
            return "no project context".to_string();
        }
        self.sections
            .iter()
            .map(|s| format!("{s:?}").to_lowercase())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Estimated cost of sending this context with a prompt, using the
    /// default [`CostModel`].
    pub fn estimate_cost(&self) -> CostEstimate {
        self.estimate_cost_with(&CostModel::default())
    }

    /// Estimated cost of sending this context with a prompt under `model`.
    pub fn estimate_cost_with(&self, model: &CostModel) -> CostEstimate {
        let context_bytes: usize = self.sections.iter().map(|s| s.nominal_bytes()).sum();
        let estimated_tokens = context_bytes
            .checked_div(model.bytes_per_token)
            .unwrap_or(0);
        CostEstimate {
            context_bytes,
            estimated_tokens,
            cost_millicents: estimated_tokens as u64 * model.millicents_per_token,
        }
    }
}

/// A cost model for estimating prompt cost from context size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CostModel {
    /// Bytes per estimated token (4 is the usual heuristic).
    pub bytes_per_token: usize,
    /// Cost in millicents (1/1000 of a cent) per token.
    pub millicents_per_token: u64,
}

impl Default for CostModel {
    fn default() -> Self {
        Self {
            bytes_per_token: 4,
            millicents_per_token: 1,
        }
    }
}

/// Estimated cost of a prompt given its disclosed context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostEstimate {
    /// Total bytes of disclosed context.
    pub context_bytes: usize,
    /// Estimated tokens (context bytes / [`CostModel::bytes_per_token`]).
    pub estimated_tokens: usize,
    /// Estimated cost in millicents.
    pub cost_millicents: u64,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn config(global: PromptLimit) -> EngineConfig {
        EngineConfig {
            global,
            overrides: BTreeMap::new(),
            small_spawn: SmallSpawnPolicy {
                max_spawn_size: 8,
                overflow: SpawnOverflow::Split,
            },
        }
    }

    fn request(rule: &str, size: usize) -> PromptRequest {
        PromptRequest {
            rule: rule.to_string(),
            size,
            is_final: false,
        }
    }

    fn final_request(rule: &str) -> PromptRequest {
        PromptRequest {
            rule: rule.to_string(),
            size: 1,
            is_final: true,
        }
    }

    fn success() -> PromptOutcome {
        PromptOutcome::Succeeded {
            output: serde_json::Value::Null,
        }
    }

    fn state_json(engine: &PromptRuleEngine) -> serde_json::Value {
        serde_json::to_value(engine.state()).unwrap()
    }

    // -- 1. Limit overrides -------------------------------------------------

    #[test]
    fn rule_limit_override_raises_and_lowers_the_global_cap() {
        let mut cfg = config(PromptLimit {
            max_concurrent: 2,
            max_total: 100,
        });
        // "burst" may raise the concurrency cap; "tight" may lower it.
        cfg.overrides.insert(
            "burst".into(),
            PromptLimit {
                max_concurrent: 5,
                max_total: 100,
            },
        );
        cfg.overrides.insert(
            "tight".into(),
            PromptLimit {
                max_concurrent: 1,
                max_total: 100,
            },
        );

        let mut engine = PromptRuleEngine::new(cfg);

        // "burst" gets the raised cap: five concurrent prompts are accepted.
        for _ in 0..5 {
            assert!(engine.submit(&request("burst", 1)).is_ok());
        }
        assert_eq!(engine.in_flight_count(), 5);
        // A sixth "burst" prompt is rejected at the raised cap.
        assert!(matches!(
            engine.submit(&request("burst", 1)),
            Err(RuleError::ConcurrencyLimit { .. })
        ));

        // "tight" gets the lowered cap: only one in flight.
        engine.reset();
        assert!(engine.submit(&request("tight", 1)).is_ok());
        assert!(matches!(
            engine.submit(&request("tight", 1)),
            Err(RuleError::ConcurrencyLimit {
                max_concurrent: 1,
                ..
            })
        ));
        // ...but a different rule still sees the global cap (2), and one
        // in-flight "tight" prompt does not block it.
        assert!(engine.submit(&request("other", 1)).is_ok());

        // Total limits are per-rule caps over the global counter.
        let mut cfg = config(PromptLimit {
            max_concurrent: 10,
            max_total: 3,
        });
        cfg.overrides.insert(
            "cheap".into(),
            PromptLimit {
                max_concurrent: 10,
                max_total: 1,
            },
        );
        let mut engine = PromptRuleEngine::new(cfg);
        assert!(engine.submit(&request("cheap", 1)).is_ok());
        assert!(matches!(
            engine.submit(&request("cheap", 1)),
            Err(RuleError::TotalLimit { .. })
        ));
        // The global total (3) still allows other rules.
        assert!(engine.submit(&request("other", 1)).is_ok());
    }

    // -- 2. Final slot ------------------------------------------------------

    #[test]
    fn final_slot_is_reserved_and_can_only_be_issued_when_drained() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 4,
            max_total: 10,
        }));
        assert_eq!(engine.final_slot(), FinalSlotState::Reserved);

        // The final prompt may not be issued while others are in flight.
        let a = engine.submit(&request("editor", 1)).unwrap();
        assert!(matches!(
            engine.submit(&final_request("editor")),
            Err(RuleError::FinalSlotBusy { pending: 1 })
        ));

        // Drain, then the final prompt takes the reserved slot.
        engine.record_response(&a[0], success()).unwrap();
        let final_handles = engine.submit(&final_request("editor")).unwrap();
        assert_eq!(final_handles.len(), 1);
        assert_eq!(engine.final_slot(), FinalSlotState::Issued);

        // A second final prompt is unavailable; normal prompts are closed.
        assert!(matches!(
            engine.submit(&final_request("editor")),
            Err(RuleError::FinalSlotUnavailable)
        ));
        assert!(matches!(
            engine.submit(&request("editor", 1)),
            Err(RuleError::SequenceClosed)
        ));

        // Completing the final prompt closes the sequence.
        engine
            .record_response(&final_handles[0], success())
            .unwrap();
        assert_eq!(engine.final_slot(), FinalSlotState::Closed);
    }

    // -- 3. Repeated small spawns -------------------------------------------

    #[test]
    fn repeated_small_spawns_are_accepted_under_the_rule() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 3,
            max_total: 100,
        }));
        // Many small spawns, within the small-spawn maximum: all accepted
        // while the limits allow.
        for i in 0..3 {
            let handles = engine.submit(&request("editor", 4)).unwrap();
            assert_eq!(handles.len(), 1, "small spawn {i} must be one prompt");
        }
        assert_eq!(engine.in_flight_count(), 3);
        // The fourth exceeds the concurrency cap.
        assert!(matches!(
            engine.submit(&request("editor", 4)),
            Err(RuleError::ConcurrencyLimit { .. })
        ));
    }

    #[test]
    fn oversized_spawn_is_split_into_small_chunks_under_split_policy() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 10,
            max_total: 100,
        }));
        // max_spawn_size is 8; a 24-unit spawn splits into 3 chunks of 8.
        let handles = engine.submit(&request("editor", 24)).unwrap();
        assert_eq!(handles.len(), 3);
        assert_eq!(engine.in_flight_count(), 3);
        let sizes: Vec<usize> = engine.in_flight().iter().map(|p| p.size).collect();
        assert_eq!(sizes, vec![8, 8, 8]);
        // Every chunk is within the small-spawn maximum.
        assert!(sizes.iter().all(|&s| s <= 8));
        // Chunks are separate handles and separate log entries.
        assert_ne!(handles[0], handles[1]);
        assert_eq!(engine.actions().len(), 3);
    }

    #[test]
    fn oversized_spawn_is_rejected_under_reject_policy() {
        let mut cfg = config(PromptLimit {
            max_concurrent: 10,
            max_total: 100,
        });
        cfg.small_spawn.overflow = SpawnOverflow::Reject;
        let mut engine = PromptRuleEngine::new(cfg);
        assert!(matches!(
            engine.submit(&request("editor", 9)),
            Err(RuleError::SpawnTooLarge {
                size: 9,
                max_spawn_size: 8
            })
        ));
        assert_eq!(engine.in_flight_count(), 0);
        // A spawn within the bound is still fine.
        assert!(engine.submit(&request("editor", 8)).is_ok());
    }

    // -- 4. Delayed responses after reset ------------------------------------

    #[test]
    fn response_after_reset_is_discarded_and_leaves_state_unchanged() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 4,
            max_total: 10,
        }));
        let handles = engine.submit(&request("editor", 1)).unwrap();
        engine.reset();

        let before = state_json(&engine);
        let outcome = engine.record_response(&handles[0], success()).unwrap();
        assert_eq!(
            outcome,
            ResponseRecorded::Discarded {
                handle: handles[0].clone()
            }
        );
        // The discarded response mutated nothing: state and log are identical.
        assert_eq!(state_json(&engine), before);
        assert_eq!(engine.in_flight_count(), 0);

        // A never-seen handle is still an error.
        assert!(matches!(
            engine.record_response("prompt-999", success()),
            Err(RuleError::UnknownHandle(_))
        ));
    }

    // -- 5. Provider failures -------------------------------------------------

    #[test]
    fn provider_failure_is_recorded_without_corrupting_state() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 4,
            max_total: 10,
        }));
        let a = engine.submit(&request("editor", 1)).unwrap();
        let b = engine.submit(&request("editor", 1)).unwrap();

        engine
            .record_response(
                &a[0],
                PromptOutcome::Failed {
                    reason: "provider timeout".into(),
                },
            )
            .unwrap();

        // The failure is recorded...
        assert_eq!(engine.failures().len(), 1);
        assert_eq!(engine.failures()[0].handle, a[0]);
        assert_eq!(engine.failures()[0].reason, "provider timeout");
        assert_eq!(engine.failures()[0].rule, "editor");
        // ...and state stays consistent: one prompt still in flight, counters
        // intact, and the engine keeps working.
        assert_eq!(engine.in_flight_count(), 1);
        assert_eq!(engine.issued_total(), 2);
        let c = engine.submit(&request("editor", 1)).unwrap();
        assert_eq!(engine.in_flight_count(), 2);
        engine.record_response(&b[0], success()).unwrap();
        engine.record_response(&c[0], success()).unwrap();
        assert_eq!(engine.in_flight_count(), 0);
    }

    // -- 6. Rejected requests leave the world unchanged -----------------------

    #[test]
    fn rejected_request_leaves_world_and_action_log_unchanged() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 1,
            max_total: 10,
        }));
        let first = engine.submit(&request("editor", 1)).unwrap();
        let before = state_json(&engine);
        let actions_before = engine.actions().len();

        // Rejected: concurrency cap reached.
        assert!(engine.submit(&request("editor", 1)).is_err());
        assert_eq!(state_json(&engine), before);
        assert_eq!(engine.actions().len(), actions_before);

        // Rejected: an over-large spawn under Reject policy (also unchanged).
        let mut cfg = config(PromptLimit {
            max_concurrent: 4,
            max_total: 10,
        });
        cfg.small_spawn.overflow = SpawnOverflow::Reject;
        let mut engine2 = PromptRuleEngine::new(cfg);
        let before2 = state_json(&engine2);
        assert!(engine2.submit(&request("editor", 99)).is_err());
        assert_eq!(state_json(&engine2), before2);
        assert_eq!(engine2.actions().len(), 0);

        // A valid action does change the world (sanity check): completing the
        // in-flight prompt and submitting again mutates state.
        engine.record_response(&first[0], success()).unwrap();
        assert_ne!(state_json(&engine), before);
    }

    // -- 7. Recover reservations ----------------------------------------------

    #[test]
    fn reserved_slots_and_limits_are_recovered_on_failure_and_reset() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 2,
            max_total: 4,
        }));

        // A failing final prompt recovers the reserved final slot.
        let final_handles = engine.submit(&final_request("editor")).unwrap();
        assert_eq!(engine.final_slot(), FinalSlotState::Issued);
        engine
            .record_response(
                &final_handles[0],
                PromptOutcome::Failed {
                    reason: "provider error".into(),
                },
            )
            .unwrap();
        assert_eq!(engine.final_slot(), FinalSlotState::Reserved);
        assert_eq!(engine.in_flight_count(), 0);
        // The slot can be re-issued: no leak.
        let retry = engine.submit(&final_request("editor")).unwrap();
        assert_eq!(retry.len(), 1);
        engine.record_response(&retry[0], success()).unwrap();
        assert_eq!(engine.final_slot(), FinalSlotState::Closed);

        // Reset recovers everything: counters, in-flight, final slot.
        engine.reset();
        assert_eq!(engine.in_flight_count(), 0);
        assert_eq!(engine.issued_total(), 0);
        assert_eq!(engine.final_slot(), FinalSlotState::Reserved);
        // Full capacity is available again.
        let a = engine.submit(&request("editor", 1)).unwrap();
        let b = engine.submit(&request("editor", 1)).unwrap();
        assert_eq!(engine.in_flight_count(), 2);
        assert!(engine.submit(&request("editor", 1)).is_err());
        engine.record_response(&a[0], success()).unwrap();
        engine.record_response(&b[0], success()).unwrap();
        assert_eq!(engine.in_flight_count(), 0);
    }

    // -- 8. Deterministic replay ----------------------------------------------

    #[test]
    fn valid_action_log_replays_to_identical_state() {
        let cfg = config(PromptLimit {
            max_concurrent: 4,
            max_total: 20,
        });
        let mut engine = PromptRuleEngine::new(cfg.clone());

        // A script exercising every valid action kind.
        let a = engine.submit(&request("editor", 1)).unwrap();
        // 24 units split into 3 chunks of 8: 1 + 3 = 4, exactly at the cap.
        let split = engine.submit(&request("editor", 24)).unwrap();
        engine
            .record_response(
                &a[0],
                PromptOutcome::Failed {
                    reason: "boom".into(),
                },
            )
            .unwrap();
        engine.record_response(&split[0], success()).unwrap();
        engine.reset();
        let b = engine.submit(&request("editor", 2)).unwrap();
        engine.record_response(&b[0], success()).unwrap();
        let final_handles = engine.submit(&final_request("editor")).unwrap();
        engine
            .record_response(&final_handles[0], success())
            .unwrap();

        let original_state = state_json(&engine);
        let replayed = PromptRuleEngine::replay(&cfg, engine.actions()).unwrap();
        assert_eq!(state_json(&replayed), original_state);
        assert_eq!(replayed.actions(), engine.actions());

        // A hand-diverged log (wrong handle) is reported, not silently
        // accepted.
        let mut bad = engine.actions().to_vec();
        if let Action::Issue { handle, .. } = &mut bad[0] {
            *handle = "prompt-42".into();
        }
        assert!(matches!(
            PromptRuleEngine::replay(&cfg, &bad),
            Err(RuleError::LogDesync { .. })
        ));
    }

    // -- 9. Peak-load profile --------------------------------------------------

    #[test]
    fn peak_load_run_meets_the_profile() {
        let cfg = config(PromptLimit {
            max_concurrent: 4,
            max_total: 1000,
        });
        let requests: Vec<PromptRequest> = (0..40).map(|_| request("peak", 1)).collect();
        let mut engine = PromptRuleEngine::new(cfg);
        let run = peak_load_run(&mut engine, &requests);

        let profile = PeakLoadProfile {
            max_concurrent: 4,
            total_prompts: 40,
            max_ticks: 60,
        };
        assert_eq!(run.completed, 40);
        assert!(run.peak_concurrent <= 4);
        assert!(
            profile.is_met(&run),
            "violations: {:?}",
            profile.violations(&run)
        );

        // A too-tight profile reports violations.
        let tight = PeakLoadProfile {
            max_concurrent: 4,
            total_prompts: 40,
            max_ticks: 10,
        };
        assert!(!tight.is_met(&run));
        assert!(!tight.violations(&run).is_empty());
    }

    // -- 10. Context disclosure and cost estimate -------------------------------

    #[test]
    fn context_disclosure_shows_what_leaves_the_machine_and_estimates_cost() {
        let mut disclosure = ContextDisclosure::default();
        assert_eq!(disclosure.describe(), "no project context");
        assert_eq!(disclosure.estimate_cost().context_bytes, 0);

        disclosure.sections.insert(ContextSection::Manifest);
        assert!(disclosure.includes(ContextSection::Manifest));
        assert!(!disclosure.includes(ContextSection::Scene));
        let manifest_cost = disclosure.estimate_cost();
        assert_eq!(manifest_cost.context_bytes, 512);
        assert_eq!(manifest_cost.estimated_tokens, 512 / 4);
        assert_eq!(
            manifest_cost.cost_millicents,
            manifest_cost.estimated_tokens as u64
        );

        disclosure.sections.insert(ContextSection::Scene);
        assert_eq!(
            disclosure.disclosed(),
            vec![ContextSection::Manifest, ContextSection::Scene]
        );
        let scene_cost = disclosure.estimate_cost();
        assert!(scene_cost.context_bytes > manifest_cost.context_bytes);
        assert!(scene_cost.cost_millicents > manifest_cost.cost_millicents);
        assert!(disclosure.describe().contains("manifest"));
        assert!(disclosure.describe().contains("scene"));

        // A custom cost model scales the estimate.
        let model = CostModel {
            bytes_per_token: 2,
            millicents_per_token: 10,
        };
        let custom = disclosure.estimate_cost_with(&model);
        assert_eq!(custom.estimated_tokens, scene_cost.context_bytes / 2);
        assert_eq!(custom.cost_millicents, custom.estimated_tokens as u64 * 10);
    }

    // -- 11. Resume from storage ------------------------------------------------

    #[test]
    fn interrupted_job_resumes_from_storage_without_reissuing() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 4,
            max_total: 10,
        }));
        let handles = engine.submit(&request("editor", 1)).unwrap();
        let issued_before = engine.issued_total();
        let saved = engine.save();
        drop(engine);

        // A fresh engine resumes from storage: the in-flight prompt is still
        // there, and recording its response issues no new inference call.
        let mut resumed = PromptRuleEngine::load(&saved).unwrap();
        assert_eq!(resumed.in_flight_count(), 1);
        assert_eq!(resumed.in_flight()[0].handle, handles[0]);
        assert_eq!(resumed.issued_total(), issued_before);

        let outcome = resumed.record_response(&handles[0], success()).unwrap();
        assert_eq!(
            outcome,
            ResponseRecorded::Applied {
                handle: handles[0].clone()
            }
        );
        assert_eq!(resumed.in_flight_count(), 0);
        // No re-issue: the total is unchanged.
        assert_eq!(resumed.issued_total(), issued_before);

        // The generation survives storage too: a response for a handle the
        // *original* engine retired is still discarded after resume.
        let mut engine2 = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 4,
            max_total: 10,
        }));
        let h2 = engine2.submit(&request("editor", 1)).unwrap();
        let saved2 = engine2.save();
        engine2.reset();
        let mut resumed2 = PromptRuleEngine::load(&saved2).unwrap();
        // The resumed engine (saved pre-reset) still applies the response...
        assert!(matches!(
            resumed2.record_response(&h2[0], success()).unwrap(),
            ResponseRecorded::Applied { .. }
        ));
        // ...while the original engine discarded it.
        assert!(matches!(
            engine2.record_response(&h2[0], success()).unwrap(),
            ResponseRecorded::Discarded { .. }
        ));

        // Invalid storage is an error, not a panic.
        assert!(PromptRuleEngine::load("not json").is_err());
    }

    // -- Misc: serde round-trip of config/state ---------------------------------

    #[test]
    fn engine_state_round_trips_through_json() {
        let mut engine = PromptRuleEngine::new(config(PromptLimit {
            max_concurrent: 2,
            max_total: 5,
        }));
        let a = engine.submit(&request("editor", 3)).unwrap();
        engine.record_response(&a[0], success()).unwrap();
        let text = engine.save();
        let loaded = PromptRuleEngine::load(&text).unwrap();
        assert_eq!(loaded.state(), engine.state());
        assert_eq!(loaded.config(), engine.config());
    }
}
