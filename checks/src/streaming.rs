//! Streaming replay-gate checks — PLAN.md box 617, phase 1 (native baseline).
//!
//! Box 617 reads: *"When streaming lands, prove an incomplete but faster scene
//! fails the replay gate. Exercise stationary dispatch, oversubscribed
//! preparation, competing uploads and delayed shaders. Add depth-history and
//! GPU timing checks when introducing occlusion culling."*
//!
//! Streaming is not yet an engine feature, so this module lands the box as a
//! checks-level fixture and gate:
//!
//! - [`StreamingRecord`] models a scene whose required assets stream in over
//!   ticks, and [`streaming_replay_gate`] — the streaming complement of
//!   [`TargetProfile::check`](crate::TargetProfile::check) and
//!   [`replay_race`](crate::replay_race) — fails an **incomplete but faster**
//!   scene (it finishes before the target tick while required assets have not
//!   all arrived) and passes a complete-and-faithful one.
//! - The four streaming contracts of PLAN.md ("Streaming and rendering
//!   contracts", items 2–5) each get a minimal deterministic fixture and a
//!   test: stationary dispatch, oversubscribed preparation, competing uploads
//!   and delayed shaders.
//! - Depth-history and GPU-timing checks are deferred by the box to the change
//!   that introduces occlusion culling; they are `#[ignore]`d stubs below
//!   rather than faked passes.
//!
//! The host running these checks does carry an AMD GPU (amdgpu, PCI
//! `1002:744C`), but this crate has no GPU backend dependency, so no GPU
//! numbers are invented here; the GPU-timing stub will query the render
//! host's adapter when occlusion culling lands.

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// The streaming model and its replay gate (box 617, claim 1).
// ---------------------------------------------------------------------------

/// One required asset of a streaming scene, with the tick it becomes resident.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamingAsset {
    /// The asset's stable identifier (a mesh, texture, pipeline, …).
    pub id: String,
    /// The tick at which the asset arrives and can be used.
    pub arrival_tick: u64,
}

/// A recorded streaming scene: the tick its required assets arrive, the tick
/// it declared itself playable, and the target tick the replay gate holds it
/// to.
///
/// This is the streaming complement of [`RaceRecord`](crate::RaceRecord): the
/// race record pins a drive against a target tick, and a streaming scene pins
/// an asset schedule against one. A scene is *complete* at tick `t` when every
/// required asset has arrived by `t`; the gate compares the two against the
/// scene's `finish_tick` and `target_tick` the same way
/// [`TargetProfile::check`](crate::TargetProfile::check) compares a best lap
/// against its target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamingRecord {
    /// The simulation tick length in milliseconds, matching the rest of the
    /// crate's records.
    pub tick_ms: u64,
    /// The tick by which the scene must be complete and playable.
    pub target_tick: u64,
    /// The tick the scene declared itself playable (finished).
    pub finish_tick: u64,
    /// The assets the scene requires, each with its arrival tick.
    pub required_assets: Vec<StreamingAsset>,
}

impl StreamingRecord {
    /// The tick the last required asset arrives — the first tick the scene is
    /// complete. `None` when the scene requires no assets.
    pub fn completion_tick(&self) -> Option<u64> {
        self.required_assets
            .iter()
            .map(|asset| asset.arrival_tick)
            .max()
    }

    /// The required assets that have not arrived by `tick`.
    pub fn pending_at(&self, tick: u64) -> Vec<&StreamingAsset> {
        self.required_assets
            .iter()
            .filter(|asset| asset.arrival_tick > tick)
            .collect()
    }

    /// Whether every required asset has arrived by `tick`.
    pub fn is_complete_at(&self, tick: u64) -> bool {
        self.required_assets
            .iter()
            .all(|asset| asset.arrival_tick <= tick)
    }
}

/// Why a streaming scene failed its replay gate.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamingError {
    /// The scene finished after the target tick: it missed its deadline even
    /// if every asset eventually arrived. The pending count is the number of
    /// required assets still in flight at the finish tick.
    #[error(
        "scene finished at tick {finish_tick}, {over_by_ticks} past the target \
         tick {target_tick}, with {pending} required asset(s) still pending"
    )]
    OverTargetTick {
        /// The tick the scene finished.
        finish_tick: u64,
        /// The target tick it missed.
        target_tick: u64,
        /// How far past the target the scene finished.
        over_by_ticks: u64,
        /// Required assets that had not arrived by the finish tick.
        pending: usize,
    },
    /// The scene declared itself playable before its required assets arrived:
    /// faster than the deadline, but incomplete.
    #[error(
        "scene declared playable at tick {finish_tick} before its required \
         assets arrived: {missing:?}"
    )]
    Incomplete {
        /// The tick the scene declared itself playable.
        finish_tick: u64,
        /// The identifiers of the required assets that had not arrived.
        missing: Vec<String>,
    },
}

/// The streaming replay gate: the streaming complement of
/// [`TargetProfile::check`](crate::TargetProfile::check).
///
/// The gate holds a scene to its deadline first, then to completeness:
///
/// - a scene that finishes **after** the target tick fails on time
///   ([`StreamingError::OverTargetTick`]), even when complete — the same
///   "target is missed by N ticks" semantics the race gate uses;
/// - a scene that finishes **before** the target tick but whose required
///   assets have not all arrived fails on completeness
///   ([`StreamingError::Incomplete`]) — the incomplete-but-faster scene box
///   617 demands;
/// - a complete scene that finishes within the target tick passes.
pub fn streaming_replay_gate(record: &StreamingRecord) -> Result<(), StreamingError> {
    if record.finish_tick > record.target_tick {
        return Err(StreamingError::OverTargetTick {
            finish_tick: record.finish_tick,
            target_tick: record.target_tick,
            over_by_ticks: record.finish_tick - record.target_tick,
            pending: record.pending_at(record.finish_tick).len(),
        });
    }
    let missing: Vec<String> = record
        .pending_at(record.finish_tick)
        .into_iter()
        .map(|asset| asset.id.clone())
        .collect();
    if !missing.is_empty() {
        return Err(StreamingError::Incomplete {
            finish_tick: record.finish_tick,
            missing,
        });
    }
    Ok(())
}

/// Build a streaming record deterministically from an arrival schedule.
///
/// The same schedule always builds the same record, so a scene can be
/// "replayed" by rebuilding it — the streaming analogue of
/// [`replay_race`](crate::replay_race) reproducing the recorded drive.
pub fn stream_scene(
    tick_ms: u64,
    target_tick: u64,
    finish_tick: u64,
    schedule: &[(&str, u64)],
) -> StreamingRecord {
    StreamingRecord {
        tick_ms,
        target_tick,
        finish_tick,
        required_assets: schedule
            .iter()
            .map(|(id, arrival_tick)| StreamingAsset {
                id: (*id).to_string(),
                arrival_tick: *arrival_tick,
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Contract 2 — stationary dispatch: "Reuse selection, not stale results".
// ---------------------------------------------------------------------------

/// The loading phase a streaming selection was made under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadingPhase {
    /// The scene is still loading; selections are provisional.
    Loading,
    /// The scene is ready; selections are final.
    Ready,
}

/// The inputs a streaming selection is valid for. A cached selection may only
/// be reused while **every** field is unchanged — focus, room, range, loading
/// phase and world revision — so a reused selection is never a stale one
/// (contract 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionValidity {
    /// The grid cell the selection is centred on.
    pub focus: [i32; 2],
    /// How many actors the selection may admit.
    pub room: u32,
    /// The query range in grid cells (squared distance bound).
    pub range: u32,
    /// The loading phase the selection was made under.
    pub loading_phase: LoadingPhase,
    /// Bumped whenever the candidate world changes.
    pub world_revision: u64,
}

/// A deterministic candidate pool: actors at integer grid positions.
#[derive(Debug, Clone, Default)]
pub struct CandidatePool {
    actors: Vec<(u32, [i32; 2])>,
}

impl CandidatePool {
    /// Build a pool from `(id, position)` pairs, kept in the given order.
    pub fn new(actors: Vec<(u32, [i32; 2])>) -> Self {
        Self { actors }
    }

    /// Whether the pool holds the given actor.
    pub fn contains(&self, id: u32) -> bool {
        self.actors.iter().any(|(known, _)| *known == id)
    }

    /// Move an actor to a new grid position.
    pub fn move_actor(&mut self, id: u32, to: [i32; 2]) {
        if let Some(entry) = self.actors.iter_mut().find(|(known, _)| *known == id) {
            entry.1 = to;
        }
    }

    /// Remove an actor from the pool.
    pub fn remove_actor(&mut self, id: u32) {
        self.actors.retain(|(known, _)| *known != id);
    }

    /// A full spatial search: the `room` nearest actors within `range` of
    /// `focus`, ordered by (squared distance, id). No cache is consulted —
    /// this is the reference a stationary dispatch is reconciled against.
    pub fn full_search(&self, validity: &SelectionValidity) -> Vec<u32> {
        // Two squared differences between i32 endpoints need up to 65 bits.
        let range_sq = i128::from(validity.range).pow(2);
        let mut hits: Vec<(u32, i128)> = self
            .actors
            .iter()
            .map(|(id, position)| {
                let dx = i128::from(position[0]) - i128::from(validity.focus[0]);
                let dy = i128::from(position[1]) - i128::from(validity.focus[1]);
                (*id, dx * dx + dy * dy)
            })
            .filter(|(_, distance_sq)| *distance_sq <= range_sq)
            .collect();
        hits.sort_by_key(|(id, distance_sq)| (*distance_sq, *id));
        hits.into_iter()
            .take(validity.room as usize)
            .map(|(id, _)| id)
            .collect()
    }
}

/// Dispatch tracker: while streaming inputs are unchanged, dispatch the
/// pending batch by **reusing the cached selection** instead of repeating the
/// spatial search and the priority sort (contract 2). Scheduling cost is
/// counted separately from time-to-playable: the counters below report how
/// much search work the dispatches actually did.
#[derive(Debug, Default)]
pub struct DispatchTracker {
    validity: Option<SelectionValidity>,
    selected: Vec<u32>,
    /// Spatial searches actually run (scheduling cost, not wall time).
    pub spatial_searches: usize,
    /// Priority sorts actually run (scheduling cost, not wall time).
    pub sorts: usize,
}

impl DispatchTracker {
    /// A tracker with a cold cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Dispatch the pending batch under `validity`.
    ///
    /// When the cached selection's validity matches and every selected actor
    /// is still in the pool, the cached selection is returned as-is — no
    /// spatial search, no sort. Otherwise the cache is reconciled (dropped if
    /// stale) and a full search runs.
    pub fn dispatch(&mut self, pool: &CandidatePool, validity: SelectionValidity) -> &[u32] {
        if self.validity == Some(validity) && self.selected.iter().all(|id| pool.contains(*id)) {
            return &self.selected;
        }
        self.reconcile(pool);
        self.spatial_searches += 1;
        self.sorts += 1;
        self.selected = pool.full_search(&validity);
        self.validity = Some(validity);
        &self.selected
    }

    /// Reconcile a failed cache: when the cached selection references actors
    /// the pool no longer holds, drop it so the next dispatch re-searches
    /// instead of returning stale results.
    pub fn reconcile(&mut self, pool: &CandidatePool) {
        if !self.selected.is_empty() && !self.selected.iter().all(|id| pool.contains(*id)) {
            self.selected.clear();
            self.validity = None;
        }
    }
}

// ---------------------------------------------------------------------------
// Contract 3 — oversubscribed preparation: "Separate preparation capacity
// from residency".
// ---------------------------------------------------------------------------

/// The lifecycle state of a prepared actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepState {
    /// Queued for preparation.
    Pending,
    /// Occupying a worker slot, being prepared.
    Preparing,
    /// Prepared but not yet published: resident (consuming the memory
    /// budget) while holding **no** worker slot.
    Prepared,
    /// Published and active.
    Published,
    /// Retired as obsolete: memory freed, never published.
    Retired,
}

/// One actor's preparation profile.
#[derive(Debug, Clone, Copy)]
pub struct PrepActor {
    /// The actor's stable identifier.
    pub id: u32,
    /// The memory the actor occupies once prepared (resident bytes).
    pub bytes: u64,
    /// How many ticks preparation occupies a worker slot.
    pub prepare_ticks: u64,
}

/// The independent limits a preparation run is held to.
#[derive(Debug, Clone, Copy)]
pub struct PreparationConfig {
    /// Worker slots: how many preparation jobs may be unfinished at once.
    pub worker_slots: usize,
    /// The residency budget: resident bytes (prepared + published actors).
    pub resident_budget_bytes: u64,
    /// How many actors form a batch. A batch publishes only when every live
    /// member is ready — readiness is re-checked before publication.
    pub batch_size: usize,
}

/// One tick of a preparation run, as recorded by [`preparation_run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparationTick {
    /// The tick this record describes.
    pub tick: u64,
    /// Actors that started preparing this tick.
    pub started: Vec<u32>,
    /// Actors that finished preparing this tick.
    pub completed: Vec<u32>,
    /// Actors published this tick (a whole ready batch).
    pub published: Vec<u32>,
    /// Actors retired as obsolete this tick.
    pub retired: Vec<u32>,
    /// Unfinished preparation jobs after the tick (≤ worker slots).
    pub unfinished: usize,
    /// Resident bytes after the tick (≤ the residency budget).
    pub resident_bytes: u64,
    /// Prepared-but-hidden actors after the tick: resident memory, no slot.
    pub hidden_prepared: usize,
    /// Published actors after the tick.
    pub published_count: usize,
}

/// The result of a preparation run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparationRun {
    /// The per-tick record of the run.
    pub ticks: Vec<PreparationTick>,
    /// The final state of every actor, by id.
    pub final_states: Vec<(u32, PrepState)>,
}

/// Run an oversubscribed preparation to completion, deterministically.
///
/// More actors than worker slots are requested; the run separates preparation
/// capacity (`worker_slots` unfinished jobs) from residency
/// (`resident_budget_bytes`), admits jobs only while the projected residency
/// (resident bytes plus in-flight bytes) fits the budget, and processes each
/// tick in a fixed order:
///
/// 1. retire actors marked obsolete while pending or preparing;
/// 2. publish batches whose live members are all prepared — the readiness
///    re-check before publication;
/// 3. complete jobs whose preparation time has elapsed;
/// 4. start pending jobs in batch and id order while slots and the residency
///    budget allow.
///
/// Because publication (step 2) precedes completion (step 3), a batch that
/// completes at tick `t` publishes at tick `t + 1` or later: the actors are
/// *prepared but hidden* in between — consuming memory, not worker slots.
pub fn preparation_run(
    config: &PreparationConfig,
    actors: &[PrepActor],
    batches: &[Vec<u32>],
    obsolete_at: &[(u32, u64)],
    max_ticks: u64,
) -> PreparationRun {
    let index_of = |id: u32| actors.iter().position(|actor| actor.id == id);
    let mut states = vec![PrepState::Pending; actors.len()];
    let mut preparing_since: Vec<Option<u64>> = vec![None; actors.len()];
    let mut obsolete_tick: Vec<Option<u64>> = vec![None; actors.len()];
    for (id, tick) in obsolete_at {
        if let Some(index) = index_of(*id) {
            obsolete_tick[index] = Some(*tick);
        }
    }

    let mut resident_bytes: u64 = 0;
    let mut preparing_bytes: u64 = 0;
    let mut unfinished: usize = 0;
    let mut ticks: Vec<PreparationTick> = Vec::new();

    for tick in 0..max_ticks {
        let mut started = Vec::new();
        let mut completed = Vec::new();
        let mut published = Vec::new();
        let mut retired = Vec::new();

        // 1. Retire obsolete actors (pending or preparing).
        for index in 0..actors.len() {
            if obsolete_tick[index] == Some(tick)
                && matches!(states[index], PrepState::Pending | PrepState::Preparing)
            {
                if states[index] == PrepState::Preparing {
                    unfinished -= 1;
                    preparing_bytes -= actors[index].bytes;
                }
                states[index] = PrepState::Retired;
                retired.push(actors[index].id);
            }
        }

        // 2. Publish ready batches: readiness is re-checked before
        //    publication, and retired members are skipped.
        for batch in batches {
            let live: Vec<usize> = batch
                .iter()
                .filter_map(|id| index_of(*id))
                .filter(|index| states[*index] != PrepState::Retired)
                .collect();
            if live.is_empty() {
                continue;
            }
            if live
                .iter()
                .all(|index| states[*index] == PrepState::Prepared)
            {
                for index in live {
                    states[index] = PrepState::Published;
                    published.push(actors[index].id);
                }
            }
        }

        // 3. Complete jobs whose preparation time has elapsed.
        for index in 0..actors.len() {
            if states[index] == PrepState::Preparing {
                let since = preparing_since[index].expect("a preparing actor has a start");
                if since + actors[index].prepare_ticks <= tick {
                    states[index] = PrepState::Prepared;
                    preparing_since[index] = None;
                    unfinished -= 1;
                    preparing_bytes -= actors[index].bytes;
                    resident_bytes += actors[index].bytes;
                    completed.push(actors[index].id);
                }
            }
        }

        // 4. Start pending jobs in batch and id order while slots and the
        //    residency budget allow. Admission is projected: resident bytes
        //    plus in-flight bytes must fit the budget.
        'start: for batch in batches {
            for &id in batch {
                if unfinished >= config.worker_slots {
                    break 'start;
                }
                let Some(index) = index_of(id) else {
                    continue;
                };
                if states[index] != PrepState::Pending {
                    continue;
                }
                if resident_bytes + preparing_bytes + actors[index].bytes
                    > config.resident_budget_bytes
                {
                    break 'start;
                }
                states[index] = PrepState::Preparing;
                preparing_since[index] = Some(tick);
                unfinished += 1;
                preparing_bytes += actors[index].bytes;
                started.push(id);
            }
        }

        let hidden_prepared = states
            .iter()
            .filter(|state| **state == PrepState::Prepared)
            .count();
        let published_count = states
            .iter()
            .filter(|state| **state == PrepState::Published)
            .count();
        ticks.push(PreparationTick {
            tick,
            started,
            completed,
            published,
            retired,
            unfinished,
            resident_bytes,
            hidden_prepared,
            published_count,
        });

        if states
            .iter()
            .all(|state| matches!(state, PrepState::Published | PrepState::Retired))
        {
            break;
        }
    }

    PreparationRun {
        ticks,
        final_states: actors
            .iter()
            .map(|actor| (actor.id, states[index_of(actor.id).expect("actor exists")]))
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Contract 4 — competing uploads: "Account for competing uploads together".
// ---------------------------------------------------------------------------

/// What an upload moves to the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadKind {
    /// A mesh's bytes.
    Mesh,
    /// An image's bytes.
    Image,
}

/// A queued upload: logical asset bytes moving to the GPU.
#[derive(Debug, Clone)]
pub struct UploadJob {
    /// The asset's stable identifier.
    pub id: String,
    /// Whether this is mesh or image bytes.
    pub kind: UploadKind,
    /// The asset's logical size in bytes.
    pub bytes: u64,
    /// The tick the job entered the queue.
    pub queued_at: u64,
    /// The mesh this job replaces, when it is a mesh edit. The replaced mesh
    /// stays drawable until the replacement is fully uploaded.
    pub replaces: Option<String>,
}

/// The shared frame allowance an upload run is reconciled against.
#[derive(Debug, Clone, Copy)]
pub struct UploadConfig {
    /// The hard per-tick limit: GPU transfer bytes never exceed this.
    pub frame_allowance_bytes: u64,
    /// The soft per-tick limit; overshoot above it is recorded, not blocked.
    pub soft_limit_bytes: u64,
}

/// One tick of upload reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadTick {
    /// The tick this record describes.
    pub tick: u64,
    /// GPU transfer bytes this tick (≤ the hard allowance).
    pub transferred: u64,
    /// Jobs fully transferred this tick — each job completes exactly once.
    pub completed: Vec<String>,
    /// Jobs partially transferred this tick (split across ticks).
    pub in_flight: Vec<String>,
    /// Bytes over the soft limit this tick (recorded, not blocked).
    pub soft_overshoot: u64,
    /// The meshes drawable after this tick: the replaced mesh stays drawable
    /// until its replacement is fully uploaded.
    pub drawable_after: Vec<String>,
}

/// The result of an upload reconciliation run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadRun {
    /// The per-tick record of the run.
    pub ticks: Vec<UploadTick>,
    /// The meshes drawable at the end of the run.
    pub drawable: Vec<String>,
    /// Total logical asset bytes queued.
    pub logical_bytes: u64,
    /// Total GPU transfer bytes actually moved.
    pub transferred_bytes: u64,
}

/// Reconcile competing mesh and image uploads against one shared frame
/// allowance, deterministically (contract 4).
///
/// Jobs are served in queue (arrival) order across **both** kinds — mesh and
/// image bytes compete for the same per-tick allowance. A job larger than the
/// allowance is split into chunks and finishes over several ticks (split
/// before submission for the hard limit); each job's bytes transfer exactly
/// once, and logical asset bytes are tracked separately from GPU transfer
/// bytes. Ticks over the soft limit record their overshoot. A mesh edit keeps
/// the replaced mesh drawable until the replacement is fully uploaded.
pub fn upload_reconciliation(
    config: &UploadConfig,
    jobs: &[UploadJob],
    initial_drawable: &[String],
    max_ticks: u64,
) -> UploadRun {
    let mut transferred_per_job = vec![0u64; jobs.len()];
    let mut drawable: Vec<String> = initial_drawable.to_vec();
    let mut ticks: Vec<UploadTick> = Vec::new();
    let mut transferred_bytes: u64 = 0;

    for tick in 0..max_ticks {
        let mut budget = config.frame_allowance_bytes;
        let mut transferred = 0u64;
        let mut completed = Vec::new();
        let mut in_flight = Vec::new();

        for index in 0..jobs.len() {
            if budget == 0 {
                break;
            }
            let job = &jobs[index];
            if job.queued_at > tick {
                continue;
            }
            let remaining = job.bytes - transferred_per_job[index];
            if remaining == 0 {
                continue;
            }
            let take = remaining.min(budget);
            transferred_per_job[index] += take;
            budget -= take;
            transferred += take;
            transferred_bytes += take;
            if transferred_per_job[index] == job.bytes {
                completed.push(job.id.clone());
                if job.kind == UploadKind::Mesh {
                    if let Some(old) = &job.replaces {
                        drawable.retain(|id| id != old);
                    }
                    drawable.push(job.id.clone());
                }
            } else {
                in_flight.push(job.id.clone());
            }
        }

        let soft_overshoot = transferred.saturating_sub(config.soft_limit_bytes);
        ticks.push(UploadTick {
            tick,
            transferred,
            completed,
            in_flight,
            soft_overshoot,
            drawable_after: drawable.clone(),
        });

        if transferred_per_job
            .iter()
            .zip(jobs)
            .all(|(done, job)| *done == job.bytes)
        {
            break;
        }
    }

    UploadRun {
        ticks,
        drawable,
        logical_bytes: jobs.iter().map(|job| job.bytes).sum(),
        transferred_bytes,
    }
}

// ---------------------------------------------------------------------------
// Contract 5 — delayed shaders: "End shader warm-up on readiness, not a frame
// count".
// ---------------------------------------------------------------------------

/// The outcome of a cold-entry shader warm-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarmupReport {
    /// The tick the view entered: the readiness of the required pipelines,
    /// never a fixed frame count.
    pub entry_tick: u64,
    /// Pipelines that compiled in time — counted as successful warm-up.
    pub succeeded: Vec<String>,
    /// Pipelines that timed out and used an explicit fallback — explicitly
    /// **not** counted as successful warm-up.
    pub fell_back: Vec<String>,
    /// Pipelines that timed out (with or without a fallback).
    pub timed_out: Vec<String>,
    /// Landmark visibility per tick through the handoff (`0..=entry_tick`):
    /// landmarks stay visible while pipelines compile when a fallback covers
    /// every not-yet-ready pipeline.
    pub landmark_visible: Vec<bool>,
}

/// Why a warm-up could not end.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WarmupError {
    /// A required pipeline was not ready by the timeout and has no explicit
    /// fallback, so the warm-up can neither succeed nor fall back.
    #[error("pipeline {id} was not ready by tick {timeout_tick} and has no explicit fallback")]
    NoFallback {
        /// The pipeline that could not be resolved.
        id: String,
        /// The tick the warm-up gave up on it.
        timeout_tick: u64,
    },
}

/// End a cold-entry shader warm-up on readiness, not on a frame count
/// (contract 5).
///
/// The active view's `required` pipelines compile on a delayed schedule
/// (`ready_at`). A pipeline ready by `timeout_tick` counts as successful
/// warm-up; one that is not ready by then times out and uses its explicit
/// fallback when it has one, otherwise the warm-up errors. Pipelines belonging
/// to unrelated cameras (`unrelated_ready_at`) never block entry. Landmarks
/// stay visible through the handoff: a landmark is visible at tick `t` when
/// the view has entered, or every required pipeline not yet ready at `t` is
/// covered by a fallback.
pub fn shader_warmup(
    required: &[String],
    ready_at: &[(String, u64)],
    timeout_tick: u64,
    fallbacks: &[String],
    unrelated_ready_at: &[(String, u64)],
) -> Result<WarmupReport, WarmupError> {
    let ready_by = |id: &str, tick: u64| -> bool {
        ready_at
            .iter()
            .any(|(pipeline, ready)| pipeline == id && *ready <= tick)
    };
    let ready_tick_of = |id: &str| -> Option<u64> {
        ready_at
            .iter()
            .find(|(pipeline, _)| pipeline == id)
            .map(|(_, ready)| *ready)
    };

    let mut succeeded = Vec::new();
    let mut fell_back = Vec::new();
    let mut timed_out = Vec::new();
    let mut entry_tick: u64 = 0;

    for pipeline in required {
        match ready_tick_of(pipeline) {
            Some(ready) if ready <= timeout_tick => {
                succeeded.push(pipeline.clone());
                entry_tick = entry_tick.max(ready);
            }
            _ => {
                timed_out.push(pipeline.clone());
                if fallbacks.iter().any(|f| f == pipeline) {
                    fell_back.push(pipeline.clone());
                    // The view waits for the fallback decision: entry cannot
                    // happen before the timeout that produced it.
                    entry_tick = entry_tick.max(timeout_tick);
                } else {
                    return Err(WarmupError::NoFallback {
                        id: pipeline.clone(),
                        timeout_tick,
                    });
                }
            }
        }
    }

    // Unrelated cameras' pipelines are recorded but never block entry.
    let _ = unrelated_ready_at;

    let landmark_visible = (0..=entry_tick)
        .map(|tick| {
            tick >= entry_tick
                || required.iter().all(|pipeline| {
                    ready_by(pipeline, tick) || fallbacks.iter().any(|f| f == pipeline)
                })
        })
        .collect();

    Ok(WarmupReport {
        entry_tick,
        succeeded,
        fell_back,
        timed_out,
        landmark_visible,
    })
}

// ---------------------------------------------------------------------------
// Depth history and GPU timing — deferred by box 617 to occlusion culling.
// ---------------------------------------------------------------------------

// Box 617: *"Add depth-history and GPU timing checks when introducing
// occlusion culling."* Occlusion culling is not yet an engine feature, so the
// two checks below are `#[ignore]`d stubs documenting the future intent rather
// than faked passes. The host carries an AMD GPU (amdgpu, PCI `1002:744C`),
// but this crate has no GPU backend dependency, so no GPU numbers are
// invented here.

/// Depth-history check, deferred to occlusion culling.
///
/// Intent: the occlusion-cull depth history must be built from the current
/// viewport's depth extremes. A history recorded under a different viewport,
/// projection or resize generation is invalid and must be rejected rather
/// than reused, and an empty history must fall back to "no occlusion" instead
/// of culling everything.
#[test]
#[ignore = "depth-history checks land with occlusion culling (box 617)"]
fn depth_history_rejects_stale_and_invalid_history() {
    todo!("depth-history checks land with occlusion culling")
}

/// GPU-timing check, deferred to occlusion culling.
///
/// Intent: on a render host with a GPU adapter, measure the occlusion-cull
/// pass (query plus readback) against the frame budget and report honest
/// numbers only when an adapter is present. This crate is CPU-only, so the
/// numbers are not invented here.
#[test]
#[ignore = "GPU timing checks land with occlusion culling (box 617)"]
fn gpu_timing_measures_culling_on_the_render_host() {
    todo!("GPU timing checks land with occlusion culling")
}

// ---------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A deterministic 5×4 grid of actors around the origin: id `i` sits at
    /// `[(i % 5) - 2, (i / 5) - 1]`.
    fn grid_actors(count: u32) -> Vec<(u32, [i32; 2])> {
        (0..count)
            .map(|id| (id, [((id % 5) as i32) - 2, ((id / 5) as i32) - 1]))
            .collect()
    }

    // -- The streaming replay gate (box 617, claim 1). ---------------------

    #[test]
    fn streaming_gate_fails_an_incomplete_but_faster_scene() {
        // The scene finishes well before the target tick (faster), but the
        // decal asset has not arrived by the finish tick.
        let record = stream_scene(33, 200, 100, &[("terrain", 40), ("decal", 160)]);
        assert!(
            record.finish_tick < record.target_tick,
            "the scene is faster than the deadline"
        );
        assert!(
            !record.is_complete_at(record.finish_tick),
            "the scene is incomplete at its finish tick"
        );
        assert_eq!(
            streaming_replay_gate(&record),
            Err(StreamingError::Incomplete {
                finish_tick: 100,
                missing: vec!["decal".to_string()],
            }),
            "an incomplete but faster scene fails the completeness gate"
        );
        // The completion tick names the first tick the scene is complete.
        assert_eq!(record.completion_tick(), Some(160));
        assert_eq!(record.pending_at(100).len(), 1);
    }

    #[test]
    fn streaming_gate_passes_a_complete_and_faithful_scene() {
        let record = stream_scene(33, 200, 150, &[("terrain", 40), ("decal", 120)]);
        assert!(record.is_complete_at(record.finish_tick));
        assert_eq!(streaming_replay_gate(&record), Ok(()));

        // Faithful: rebuilding the scene from the same schedule reproduces
        // the record exactly, and serialising it round-trips.
        let rebuilt = stream_scene(33, 200, 150, &[("terrain", 40), ("decal", 120)]);
        assert_eq!(rebuilt, record, "the same schedule replays identically");
        let json = serde_json::to_string(&record).expect("the record serialises");
        let parsed: StreamingRecord = serde_json::from_str(&json).expect("it parses");
        assert_eq!(parsed, record, "the record round-trips");
    }

    #[test]
    fn streaming_gate_fails_a_slow_scene_on_time() {
        // Incomplete and slower: the finish tick is past the target, so the
        // gate fails on time — even though the assets would all arrive.
        let record = stream_scene(33, 200, 260, &[("terrain", 40), ("decal", 300)]);
        assert_eq!(
            streaming_replay_gate(&record),
            Err(StreamingError::OverTargetTick {
                finish_tick: 260,
                target_tick: 200,
                over_by_ticks: 60,
                pending: 1,
            }),
            "a slower scene fails on time"
        );

        // A *complete* but slower scene also fails on time: the deadline
        // stands on its own, as in the race gate.
        let complete_but_slow = stream_scene(33, 200, 240, &[("terrain", 40), ("decal", 120)]);
        assert!(complete_but_slow.is_complete_at(complete_but_slow.finish_tick));
        assert!(matches!(
            streaming_replay_gate(&complete_but_slow),
            Err(StreamingError::OverTargetTick { .. })
        ));
    }

    /// The committed streaming fixture: three scenes pinning the gate's
    /// verdicts, plus a determinism check on the fixture itself.
    #[derive(Debug, serde::Deserialize)]
    struct StreamingFixture {
        #[allow(dead_code)]
        note: String,
        scenes: Vec<FixtureScene>,
    }

    #[derive(Debug, serde::Deserialize)]
    struct FixtureScene {
        name: String,
        expect: String,
        record: StreamingRecord,
    }

    fn load_streaming_fixture() -> StreamingFixture {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/streaming.json");
        serde_json::from_slice(&std::fs::read(&path).expect("the fixture is committed"))
            .expect("the fixture parses")
    }

    #[test]
    fn streaming_fixture_pins_the_gate_verdicts() {
        let fixture = load_streaming_fixture();
        assert!(
            fixture.scenes.len() >= 3,
            "the fixture pins at least the three box-617 scenes"
        );
        for scene in &fixture.scenes {
            let gate = streaming_replay_gate(&scene.record);
            match scene.expect.as_str() {
                "pass" => assert_eq!(gate, Ok(()), "scene {}", scene.name),
                "incomplete" => assert!(
                    matches!(gate, Err(StreamingError::Incomplete { .. })),
                    "scene {} fails on completeness: {gate:?}",
                    scene.name
                ),
                "over_target_tick" => assert!(
                    matches!(gate, Err(StreamingError::OverTargetTick { .. })),
                    "scene {} fails on time: {gate:?}",
                    scene.name
                ),
                other => panic!("unknown expectation {other:?} in scene {}", scene.name),
            }
            // Faithful replay: the fixture's records round-trip and rebuild
            // identically from their own schedules.
            let json = serde_json::to_string(&scene.record).expect("serialises");
            let parsed: StreamingRecord = serde_json::from_str(&json).expect("parses");
            assert_eq!(parsed, scene.record, "scene {} replays", scene.name);
        }

        // The incomplete-but-faster scene is the box's central claim.
        let faster = fixture
            .scenes
            .iter()
            .find(|scene| scene.name == "incomplete_but_faster")
            .expect("the fixture carries the box-617 scene");
        assert!(faster.record.finish_tick < faster.record.target_tick);
        assert!(!faster.record.is_complete_at(faster.record.finish_tick));
    }

    // -- Contract 2: stationary dispatch. ----------------------------------

    #[test]
    fn selection_handles_extreme_grid_distances() {
        let pool = CandidatePool::new(vec![
            (1, [i32::MAX, i32::MAX]),
            (2, [i32::MAX, i32::MIN]),
            (3, [i32::MIN, i32::MIN]),
        ]);
        let validity = SelectionValidity {
            focus: [i32::MIN; 2],
            room: 3,
            range: u32::MAX,
            loading_phase: LoadingPhase::Loading,
            world_revision: 0,
        };
        assert_eq!(pool.full_search(&validity), [3, 2]);
    }

    #[test]
    fn stationary_dispatch_reuses_selection_not_stale_results() {
        let mut pool = CandidatePool::new(grid_actors(20));
        let validity = SelectionValidity {
            focus: [0, 0],
            room: 4,
            range: 6,
            loading_phase: LoadingPhase::Loading,
            world_revision: 0,
        };

        let mut tracker = DispatchTracker::new();
        // Wave 1: the cache is cold — a full search runs.
        let first = tracker.dispatch(&pool, validity).to_vec();
        assert_eq!(tracker.spatial_searches, 1);
        assert_eq!(first.len(), 4, "the selection admits exactly `room` actors");
        assert_eq!(
            first,
            pool.full_search(&validity),
            "dispatch order matches a full search"
        );

        // Waves 2..=6: inputs unchanged — dispatch reuses the cached
        // selection without repeating the spatial search or the sort.
        for _ in 0..5 {
            let again = tracker.dispatch(&pool, validity).to_vec();
            assert_eq!(again, first, "stationary inputs dispatch identically");
        }
        assert_eq!(
            tracker.spatial_searches, 1,
            "stationary inputs never repeat the spatial search"
        );
        assert_eq!(tracker.sorts, 1, "stationary inputs never repeat the sort");

        // The world moves: the revision bumps, so the cached selection is
        // stale and a fresh search runs.
        pool.move_actor(first[0], [5, 5]);
        let moved = SelectionValidity {
            world_revision: 1,
            ..validity
        };
        let next = tracker.dispatch(&pool, moved).to_vec();
        assert_eq!(tracker.spatial_searches, 2, "a changed world re-searches");
        assert_eq!(
            next,
            pool.full_search(&moved),
            "the fresh selection matches a full search"
        );

        // Reconcile on failure: a selected actor removed from the pool
        // invalidates the cache even under unchanged validity.
        let removed = next[0];
        pool.remove_actor(removed);
        tracker.reconcile(&pool);
        let after = tracker.dispatch(&pool, moved).to_vec();
        assert_eq!(
            tracker.spatial_searches, 3,
            "reconciliation forces a re-search"
        );
        assert_eq!(after, pool.full_search(&moved));
        assert!(
            !after.contains(&removed),
            "the removed actor is not re-selected from a stale cache"
        );
    }

    // -- Contract 3: oversubscribed preparation. ---------------------------

    #[test]
    fn oversubscribed_preparation_separates_capacity_from_residency() {
        // Six actors of 100 resident bytes each, 3 preparation ticks apiece,
        // but only 2 worker slots and a 400-byte residency budget: more
        // actors than slots, within a residency budget.
        let config = PreparationConfig {
            worker_slots: 2,
            resident_budget_bytes: 400,
            batch_size: 2,
        };
        let actors: Vec<PrepActor> = (0..6)
            .map(|id| PrepActor {
                id,
                bytes: 100,
                prepare_ticks: 3,
            })
            .collect();
        let batches: Vec<Vec<u32>> = vec![vec![0, 1], vec![2, 3], vec![4, 5]];
        // Actor 5 is obsolete while pending; actor 3 becomes obsolete while
        // preparing, so its batch re-checks readiness and publishes alone.
        let obsolete_at = vec![(5u32, 1u64), (3u32, 5u64)];

        assert!(
            actors.len() > config.worker_slots,
            "the run is oversubscribed: more actors than slots"
        );

        let run = preparation_run(&config, &actors, &batches, &obsolete_at, 64);
        let again = preparation_run(&config, &actors, &batches, &obsolete_at, 64);
        assert_eq!(run, again, "the preparation run is deterministic");

        // The independent limits hold on every tick.
        for tick in &run.ticks {
            assert!(
                tick.unfinished <= config.worker_slots,
                "tick {}: unfinished jobs {} exceed the {} worker slots",
                tick.tick,
                tick.unfinished,
                config.worker_slots
            );
            assert!(
                tick.resident_bytes <= config.resident_budget_bytes,
                "tick {}: resident bytes {} exceed the residency budget",
                tick.tick,
                tick.resident_bytes
            );
        }

        // Prepared-but-hidden actors consume memory, not worker slots: the
        // tick the first batch completes, two actors are prepared but hidden
        // and hold 200 resident bytes — while the freed slots are already
        // reused by the next batch. Slots are capacity for active jobs;
        // residency is the memory the hidden actors hold.
        let hidden = run
            .ticks
            .iter()
            .find(|tick| tick.completed.contains(&0) && tick.completed.contains(&1))
            .expect("the first batch completes");
        assert_eq!(
            hidden.hidden_prepared, 2,
            "two actors are prepared but hidden"
        );
        assert_eq!(
            hidden.resident_bytes, 200,
            "hidden actors consume the memory budget without slots"
        );
        assert_eq!(hidden.published_count, 0, "nothing is published yet");
        assert_eq!(
            hidden.unfinished, config.worker_slots,
            "the freed slots are immediately capacity for the next batch"
        );
        assert!(
            hidden.started.contains(&2) && hidden.started.contains(&3),
            "the next batch reuses the freed slots"
        );

        // Progress on every batch: every actor reaches a terminal state, and
        // every batch publishes (or retires) its live members.
        for (id, state) in &run.final_states {
            assert!(
                matches!(state, PrepState::Published | PrepState::Retired),
                "actor {id} ended in {state:?}, not a terminal state"
            );
        }
        let published: Vec<u32> = run
            .ticks
            .iter()
            .flat_map(|tick| tick.published.iter().copied())
            .collect();
        assert_eq!(
            published,
            vec![0, 1, 2, 4],
            "every live actor publishes; obsolete ones never do"
        );

        // Readiness is re-checked before publication: actor 3 retired mid-
        // batch, so its batch published with actor 2 alone.
        let batch_two = run
            .ticks
            .iter()
            .find(|tick| tick.published.contains(&2))
            .expect("actor 2 publishes");
        assert_eq!(
            batch_two.published,
            vec![2],
            "the batch re-checked readiness and published only the ready member"
        );

        // Obsolete actors retire: actor 5 while pending, actor 3 while
        // preparing.
        let retired: Vec<(u64, u32)> = run
            .ticks
            .iter()
            .flat_map(|tick| tick.retired.iter().map(|id| (tick.tick, *id)))
            .collect();
        assert!(retired.contains(&(1, 5)), "actor 5 retires while pending");
        assert!(retired.contains(&(5, 3)), "actor 3 retires while preparing");
    }

    // -- Contract 4: competing uploads. ------------------------------------

    #[test]
    fn competing_uploads_reconcile_exactly_once() {
        // A 200-byte-per-tick shared frame allowance with a 150-byte soft
        // limit. A mesh edit (250 bytes, oversized → split), an image
        // (120 bytes) and a second mesh edit (100 bytes, queued during
        // loading) compete for the same allowance.
        let config = UploadConfig {
            frame_allowance_bytes: 200,
            soft_limit_bytes: 150,
        };
        let jobs = vec![
            UploadJob {
                id: "mesh_b".to_string(),
                kind: UploadKind::Mesh,
                bytes: 250,
                queued_at: 0,
                replaces: Some("mesh_a".to_string()),
            },
            UploadJob {
                id: "tex_sky".to_string(),
                kind: UploadKind::Image,
                bytes: 120,
                queued_at: 0,
                replaces: None,
            },
            UploadJob {
                id: "mesh_c".to_string(),
                kind: UploadKind::Mesh,
                bytes: 100,
                queued_at: 1,
                replaces: None,
            },
        ];
        let loading_end_tick = 1u64;

        let run = upload_reconciliation(&config, &jobs, &["mesh_a".to_string()], 64);
        let again = upload_reconciliation(&config, &jobs, &["mesh_a".to_string()], 64);
        assert_eq!(
            run.ticks, again.ticks,
            "the reconciliation is deterministic"
        );

        // The hard limit holds on every tick; soft overshoot is recorded.
        for tick in &run.ticks {
            assert!(
                tick.transferred <= config.frame_allowance_bytes,
                "tick {}: {} transfer bytes exceed the hard allowance",
                tick.tick,
                tick.transferred
            );
        }
        let overshoot: Vec<(u64, u64)> = run
            .ticks
            .iter()
            .map(|tick| (tick.tick, tick.soft_overshoot))
            .collect();
        assert_eq!(
            overshoot,
            vec![(0, 50), (1, 50), (2, 0)],
            "soft-limit overshoot is recorded, not blocked"
        );

        // Exactly-once reconciliation: logical asset bytes are tracked
        // separately from GPU transfer bytes, and every job's bytes move
        // exactly once.
        assert_eq!(run.logical_bytes, 470);
        assert_eq!(run.transferred_bytes, run.logical_bytes, "every byte moves");
        let completed: Vec<&str> = run
            .ticks
            .iter()
            .flat_map(|t| t.completed.iter().map(|s| s.as_str()))
            .collect();
        let mut unique = completed.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(
            completed.len(),
            unique.len(),
            "no job completes twice: {completed:?}"
        );
        assert_eq!(unique, vec!["mesh_b", "mesh_c", "tex_sky"]);

        // The last valid mesh stays drawable until the replacement is ready:
        // mesh_a is drawable while mesh_b is in flight, and only the fully
        // uploaded mesh_b replaces it.
        let tick_zero = run.ticks.first().expect("tick 0 exists");
        assert!(tick_zero.in_flight.contains(&"mesh_b".to_string()));
        assert_eq!(
            tick_zero.drawable_after,
            vec!["mesh_a".to_string()],
            "mesh_a stays drawable while its replacement is in flight"
        );
        let mesh_b_done = run
            .ticks
            .iter()
            .find(|tick| tick.completed.contains(&"mesh_b".to_string()))
            .expect("mesh_b completes");
        assert_eq!(
            mesh_b_done.drawable_after,
            vec!["mesh_b".to_string()],
            "the fully uploaded mesh_b replaces mesh_a exactly when it completes"
        );
        assert!(mesh_b_done.tick > 0, "mesh_b is split across ticks");
        assert_eq!(
            run.drawable,
            vec!["mesh_b", "mesh_c"],
            "the end-state drawables"
        );

        // Queue age is bounded for both kinds, across loading and play: the
        // loading phase ends at tick 1, and the mesh edit queued during
        // loading completes during play — reconciled exactly once.
        let max_age = jobs
            .iter()
            .map(|job| {
                let done = run
                    .ticks
                    .iter()
                    .find(|tick| tick.completed.contains(&job.id))
                    .map_or(job.queued_at, |tick| tick.tick);
                done - job.queued_at
            })
            .max()
            .expect("there is at least one job");
        assert!(max_age <= 2, "queue age is bounded, max {max_age}");
        let mesh_c = run
            .ticks
            .iter()
            .find(|tick| tick.completed.contains(&"mesh_c".to_string()))
            .expect("mesh_c completes");
        assert!(
            mesh_c.tick > loading_end_tick,
            "the loading-queued mesh edit completes during play"
        );
    }

    // -- Contract 5: delayed shaders. --------------------------------------

    #[test]
    fn delayed_shaders_end_on_readiness_not_frame_count() {
        // The active view requires two pipelines whose compilation is
        // delayed (ready at ticks 5 and 8). Unrelated camera pipelines are
        // ready much later and must not block entry.
        let required = vec!["terrain".to_string(), "decal".to_string()];
        let ready_at = vec![("terrain".to_string(), 5u64), ("decal".to_string(), 8u64)];
        let fallbacks = vec!["terrain".to_string(), "decal".to_string()];
        let unrelated = vec![("ui_overlay".to_string(), 50u64)];

        let report = shader_warmup(&required, &ready_at, 20, &fallbacks, &unrelated)
            .expect("the warm-up succeeds");
        assert_eq!(
            report.entry_tick, 8,
            "warm-up ends on readiness (the last pipeline's ready tick), not a frame count"
        );
        assert_eq!(report.succeeded, vec!["terrain", "decal"]);
        assert!(report.fell_back.is_empty());
        assert!(report.timed_out.is_empty());

        // Landmarks stay visible through the handoff: every tick from entry
        // through the delayed compilation is covered by a fallback.
        assert_eq!(report.landmark_visible.len() as u64, report.entry_tick + 1);
        assert!(
            report.landmark_visible.iter().all(|visible| *visible),
            "landmarks are visible through the whole handoff"
        );

        // Unrelated cameras do not block entry: entry happened at tick 8,
        // long before the unrelated pipeline's tick 50.
        assert!(report.entry_tick < 50);
    }

    #[test]
    fn shader_timeout_uses_an_explicit_fallback_not_success() {
        // `fast` compiles in time; `slow` does not, and has an explicit
        // fallback. The view enters at the timeout, and `slow` is never
        // counted as successful warm-up.
        let required = vec!["fast".to_string(), "slow".to_string()];
        let ready_at = vec![("fast".to_string(), 2u64), ("slow".to_string(), 99u64)];
        let fallbacks = vec!["slow".to_string()];

        let report = shader_warmup(&required, &ready_at, 10, &fallbacks, &[])
            .expect("the warm-up falls back instead of failing");
        assert_eq!(
            report.entry_tick, 10,
            "entry waits for the fallback decision"
        );
        assert_eq!(report.succeeded, vec!["fast"]);
        assert_eq!(report.fell_back, vec!["slow"]);
        assert_eq!(report.timed_out, vec!["slow"]);
        assert!(
            !report.succeeded.contains(&"slow".to_string()),
            "a fallback is not a successful warm-up"
        );

        // A pipeline with neither readiness nor a fallback is an error.
        let error = shader_warmup(
            &["x".to_string()],
            &[("x".to_string(), 99u64)],
            10,
            &[],
            &[],
        );
        assert_eq!(
            error,
            Err(WarmupError::NoFallback {
                id: "x".to_string(),
                timeout_tick: 10,
            })
        );
    }
}
