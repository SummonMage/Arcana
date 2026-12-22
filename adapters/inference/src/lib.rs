//! Local recorded/fake/user-supplied inference provider adapters.
//!
//! This crate provides [`InferenceProvider`] implementations used in
//! development, testing and headless operation:
//!
//! * [`RecordedProvider`] — answers jobs synchronously from a recorded map of
//!   request → response JSON. `submit` accepts any request; the job's state is
//!   `Succeeded` when a recording exists for the submitted request and
//!   `Failed` otherwise.
//! * [`FakeProvider`] — succeeds only after N polls of `state`, exercising the
//!   non-blocking submit/poll/result lifecycle without real compute.
//! * [`BYOKProvider`] — a user-supplied ("bring your own key") backend built
//!   from a [`BYOKConfig`] (endpoint and model) plus a [`BYOKCredentials`]
//!   secret. It also answers from a recorded map for testability, and keeps the
//!   credential out of project files, logs and exports.
//! * [`MixedProvider`] — composes several backends behind a single
//!   [`InferenceProvider`], routing each capability to the first backend that
//!   supports it, so managed, user-supplied and local inference sit behind one
//!   interface.
//!
//! All providers are cheap clones behind a `Mutex` and are `Send + Sync`, as
//! the [`InferenceProvider`] contract requires.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use arcana_inference::{
    Capability, InferenceError, InferenceProvider, JobQueue, JobResult, JobState,
};

pub mod jobs;

/// Canonical string key for a request value.
///
/// Two structurally equal `serde_json::Value`s serialize to the same string
/// (serde_json object keys are sorted by default), so this is a stable map key
/// for the recording table.
fn canonical(value: &serde_json::Value) -> String {
    serde_json::to_string(value).expect("serde_json::Value always serializes")
}

// ---------------------------------------------------------------------------
// RecordedProvider
// ---------------------------------------------------------------------------

/// Internal mutable state of a [`RecordedProvider`].
struct RecordedState {
    queue: JobQueue,
    /// Canonical request string → recorded response.
    recordings: HashMap<String, serde_json::Value>,
    /// Job id → bookkeeping for the submitted job.
    jobs: HashMap<String, RecordedJob>,
}

/// Bookkeeping for one job submitted to a [`RecordedProvider`].
struct RecordedJob {
    request: serde_json::Value,
    cancelled: bool,
}

/// An [`InferenceProvider`] that answers jobs from a recorded request →
/// response map.
///
/// Jobs are effectively synchronous: [`InferenceProvider::state`] reports
/// `Succeeded` immediately when a recording exists for the submitted request,
/// and `Failed` when it does not. Cancelling a job flips its state to
/// `Cancelled` even when a recording exists.
///
/// ```
/// use arcana_inference::{Capability, InferenceProvider, JobState};
/// use arcana_inference_local::RecordedProvider;
///
/// let mut provider = RecordedProvider::new(vec![Capability::Text]);
/// provider.record(
///     serde_json::json!({"prompt": "hi"}),
///     serde_json::json!({"text": "hello"}),
/// );
///
/// let job = provider
///     .submit(Capability::Text, serde_json::json!({"prompt": "hi"}))
///     .unwrap();
/// assert_eq!(provider.state(&job).unwrap(), JobState::Succeeded);
/// let result = provider.result(&job).unwrap();
/// assert_eq!(result.output, serde_json::json!({"text": "hello"}));
/// ```
pub struct RecordedProvider {
    inner: Mutex<RecordedState>,
    capabilities: Vec<Capability>,
}

impl RecordedProvider {
    /// Create a provider that declares `capabilities` and starts with an empty
    /// recording table. Use [`RecordedProvider::record`] to populate it.
    pub fn new(capabilities: impl IntoIterator<Item = Capability>) -> Self {
        Self {
            inner: Mutex::new(RecordedState {
                queue: JobQueue::default(),
                recordings: HashMap::new(),
                jobs: HashMap::new(),
            }),
            capabilities: capabilities.into_iter().collect(),
        }
    }

    /// Record a canned `response` for a future job whose `request` is
    /// structurally equal to `request`.
    pub fn record(&mut self, request: serde_json::Value, response: serde_json::Value) {
        let mut state = self.lock();
        state.recordings.insert(canonical(&request), response);
    }

    /// How many requests currently have a recording.
    pub fn recording_count(&self) -> usize {
        self.lock().recordings.len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RecordedState> {
        self.inner.lock().expect("RecordedProvider poison")
    }
}

impl InferenceProvider for RecordedProvider {
    fn capabilities(&self) -> Vec<Capability> {
        self.capabilities.clone()
    }

    fn submit(
        &self,
        capability: Capability,
        request: serde_json::Value,
    ) -> Result<String, InferenceError> {
        if !self.capabilities.contains(&capability) {
            return Err(InferenceError::CapabilityUnavailable(capability));
        }
        let mut state = self.lock();
        let job_id = state.queue.next_id("rec");
        state.jobs.insert(
            job_id.clone(),
            RecordedJob {
                request,
                cancelled: false,
            },
        );
        Ok(job_id)
    }

    fn state(&self, job_id: &str) -> Result<JobState, InferenceError> {
        let state = self.lock();
        let job = state
            .jobs
            .get(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        if job.cancelled {
            return Ok(JobState::Cancelled);
        }
        if state.recordings.contains_key(&canonical(&job.request)) {
            Ok(JobState::Succeeded)
        } else {
            Ok(JobState::Failed {
                reason: format!("no recording for request {}", canonical(&job.request)),
            })
        }
    }

    fn result(&self, job_id: &str) -> Result<JobResult, InferenceError> {
        let state = self.lock();
        let job = state
            .jobs
            .get(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        if job.cancelled {
            return Err(InferenceError::Provider(format!(
                "job {job_id} was cancelled before completion"
            )));
        }
        match state.recordings.get(&canonical(&job.request)) {
            Some(response) => Ok(JobResult {
                job_id: job_id.to_string(),
                output: response.clone(),
            }),
            None => Err(InferenceError::Provider(format!(
                "job {job_id} has no recorded response"
            ))),
        }
    }

    fn cancel(&self, job_id: &str) -> Result<(), InferenceError> {
        let mut state = self.lock();
        let job = state
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        job.cancelled = true;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// FakeProvider
// ---------------------------------------------------------------------------

/// Internal mutable state of a [`FakeProvider`].
struct FakeState {
    queue: JobQueue,
    jobs: HashMap<String, FakeJob>,
}

/// Bookkeeping for one job submitted to a [`FakeProvider`].
struct FakeJob {
    /// How many times `state` has been polled for this job.
    polls: usize,
    cancelled: bool,
}

/// An [`InferenceProvider`] that reports `Succeeded` only after a job has been
/// polled `success_after_polls` times, returning `output` as its result.
///
/// This exercises the non-blocking lifecycle: after `submit`, `state` keeps
/// returning `Running` until the poll budget is spent, then flips to
/// `Succeeded` and `result` yields the canned `output`.
///
/// ```
/// use arcana_inference::{Capability, InferenceProvider, JobState};
/// use arcana_inference_local::FakeProvider;
///
/// let provider = FakeProvider::new(
///     vec![Capability::Text],
///     2,
///     serde_json::json!({"text": "fake"}),
/// );
/// let job = provider
///     .submit(Capability::Text, serde_json::json!({}))
///     .unwrap();
/// // First poll: still running.
/// assert_eq!(provider.state(&job).unwrap(), JobState::Running);
/// // Second poll: budget spent, now succeeded.
/// assert_eq!(provider.state(&job).unwrap(), JobState::Succeeded);
/// assert_eq!(
///     provider.result(&job).unwrap().output,
///     serde_json::json!({"text": "fake"})
/// );
/// ```
pub struct FakeProvider {
    inner: Mutex<FakeState>,
    capabilities: Vec<Capability>,
    success_after_polls: usize,
    output: serde_json::Value,
}

impl FakeProvider {
    /// Create a provider that declares `capabilities`, succeeds after
    /// `success_after_polls` calls to `state`, and returns `output` as the job
    /// result.
    pub fn new(
        capabilities: impl IntoIterator<Item = Capability>,
        success_after_polls: usize,
        output: serde_json::Value,
    ) -> Self {
        Self {
            inner: Mutex::new(FakeState {
                queue: JobQueue::default(),
                jobs: HashMap::new(),
            }),
            capabilities: capabilities.into_iter().collect(),
            success_after_polls,
            output,
        }
    }

    /// The canned output returned by [`InferenceProvider::result`] once a job
    /// has succeeded.
    pub fn output(&self) -> &serde_json::Value {
        &self.output
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.inner.lock().expect("FakeProvider poison")
    }
}

impl InferenceProvider for FakeProvider {
    fn capabilities(&self) -> Vec<Capability> {
        self.capabilities.clone()
    }

    fn submit(
        &self,
        capability: Capability,
        _request: serde_json::Value,
    ) -> Result<String, InferenceError> {
        if !self.capabilities.contains(&capability) {
            return Err(InferenceError::CapabilityUnavailable(capability));
        }
        let mut state = self.lock();
        let job_id = state.queue.next_id("fake");
        state.jobs.insert(
            job_id.clone(),
            FakeJob {
                polls: 0,
                cancelled: false,
            },
        );
        Ok(job_id)
    }

    fn state(&self, job_id: &str) -> Result<JobState, InferenceError> {
        let mut state = self.lock();
        let job = state
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        if job.cancelled {
            return Ok(JobState::Cancelled);
        }
        job.polls += 1;
        if job.polls >= self.success_after_polls {
            Ok(JobState::Succeeded)
        } else {
            Ok(JobState::Running)
        }
    }

    fn result(&self, job_id: &str) -> Result<JobResult, InferenceError> {
        let state = self.lock();
        let job = state
            .jobs
            .get(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        if job.cancelled {
            return Err(InferenceError::Provider(format!(
                "job {job_id} was cancelled before completion"
            )));
        }
        if job.polls >= self.success_after_polls {
            Ok(JobResult {
                job_id: job_id.to_string(),
                output: self.output.clone(),
            })
        } else {
            Err(InferenceError::Provider(format!(
                "job {job_id} has not finished yet (polled {} time(s), needs {})",
                job.polls, self.success_after_polls
            )))
        }
    }

    fn cancel(&self, job_id: &str) -> Result<(), InferenceError> {
        let mut state = self.lock();
        let job = state
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        job.cancelled = true;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// User-supplied ("bring your own key") inference
// ---------------------------------------------------------------------------

/// Non-secret configuration for a user-supplied ("bring your own key")
/// inference backend.
///
/// The endpoint and model are safe to serialize into project files and
/// exports. The secret credential lives in [`BYOKCredentials`], which is kept
/// apart from this struct so it never ends up in a saved project or an export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BYOKConfig {
    /// Base URL of the inference endpoint.
    pub endpoint: String,
    /// Model identifier to request.
    pub model: String,
}

impl BYOKConfig {
    /// Build a config targeting `endpoint` running `model`.
    pub fn new(endpoint: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            model: model.into(),
        }
    }
}

/// The secret credential for a user-supplied backend.
///
/// Credentials are deliberately kept **outside** project files, logs and
/// exports: the [`Debug`] implementation redacts the key so it cannot leak
/// into a log line, and the type has no [`serde::Serialize`] impl so it cannot
/// be written into a project manifest or an export artifact.
#[derive(Clone, PartialEq, Eq)]
pub struct BYOKCredentials {
    api_key: String,
}

impl BYOKCredentials {
    /// Store `api_key` as the secret credential.
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
        }
    }

    /// The raw key. Callers should avoid writing this into logs or files.
    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    /// A log-safe representation that shows at most the last four characters
    /// of the key, e.g. `****cdef`.
    pub fn redacted(&self) -> String {
        let chars: Vec<char> = self.api_key.chars().collect();
        let hidden = chars.len().saturating_sub(4);
        let tail: String = chars[hidden..].iter().collect();
        format!("****{tail}")
    }
}

impl std::fmt::Debug for BYOKCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BYOKCredentials")
            .field("api_key", &self.redacted())
            .finish()
    }
}

/// A user-supplied ("bring your own key") inference backend.
///
/// It is constructed with a [`BYOKConfig`] (endpoint and model, non-secret)
/// and [`BYOKCredentials`] (the secret key, kept out of project files, logs and
/// exports) and implements [`InferenceProvider`] like every other backend, so
/// managed, user-supplied and local inference sit behind one interface.
///
/// For testability the provider answers from a recorded request → response map
/// rather than performing a network call; [`BYOKProvider::record`] feeds that
/// map. A job only submits when both an endpoint and a credential are present.
pub struct BYOKProvider {
    config: BYOKConfig,
    credentials: BYOKCredentials,
    capabilities: Vec<Capability>,
    state: Mutex<BYOKState>,
}

#[derive(Default)]
struct BYOKState {
    queue: JobQueue,
    jobs: HashMap<String, BYOKJob>,
    recordings: Vec<(String, serde_json::Value)>,
}

struct BYOKJob {
    request: serde_json::Value,
    cancelled: bool,
}

impl BYOKProvider {
    /// Build a provider for `config` using `credentials`.
    ///
    /// `capabilities` declares which capabilities the backend supports. No
    /// responses are recorded yet, so submitted jobs resolve to
    /// [`JobState::Failed`] until one is recorded with [`BYOKProvider::record`].
    pub fn new(
        config: BYOKConfig,
        credentials: BYOKCredentials,
        capabilities: impl IntoIterator<Item = Capability>,
    ) -> Self {
        Self {
            config,
            credentials,
            capabilities: capabilities.into_iter().collect(),
            state: Mutex::new(BYOKState::default()),
        }
    }

    /// Record that `request` should be answered with `response` (test stub).
    pub fn record(&mut self, request: serde_json::Value, response: serde_json::Value) {
        let key = canonical(&request);
        self.lock().recordings.push((key, response));
    }

    /// The non-secret config (endpoint and model) this provider was built with.
    pub fn config(&self) -> &BYOKConfig {
        &self.config
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BYOKState> {
        self.state
            .lock()
            .expect("BYOK provider state lock poisoned")
    }

    fn find_recording<'a>(
        state: &'a BYOKState,
        request: &serde_json::Value,
    ) -> Option<&'a serde_json::Value> {
        let key = canonical(request);
        state
            .recordings
            .iter()
            .find(|(recorded, _)| recorded == &key)
            .map(|(_, response)| response)
    }
}

impl InferenceProvider for BYOKProvider {
    fn capabilities(&self) -> Vec<Capability> {
        self.capabilities.clone()
    }

    fn submit(
        &self,
        capability: Capability,
        request: serde_json::Value,
    ) -> Result<String, InferenceError> {
        if self.config.endpoint.trim().is_empty() {
            return Err(InferenceError::Provider(
                "BYOK endpoint must not be empty".to_string(),
            ));
        }
        if self.credentials.api_key().trim().is_empty() {
            return Err(InferenceError::Provider(
                "BYOK credential must not be empty".to_string(),
            ));
        }
        if !self.capabilities.contains(&capability) {
            return Err(InferenceError::CapabilityUnavailable(capability));
        }
        let mut state = self.lock();
        let job_id = state.queue.next_id("byok");
        state.jobs.insert(
            job_id.clone(),
            BYOKJob {
                request,
                cancelled: false,
            },
        );
        Ok(job_id)
    }

    fn state(&self, job_id: &str) -> Result<JobState, InferenceError> {
        let state = self.lock();
        let job = state
            .jobs
            .get(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        if job.cancelled {
            return Ok(JobState::Cancelled);
        }
        if Self::find_recording(&state, &job.request).is_some() {
            Ok(JobState::Succeeded)
        } else {
            Ok(JobState::Failed {
                reason: "no recorded response".to_string(),
            })
        }
    }

    fn result(&self, job_id: &str) -> Result<JobResult, InferenceError> {
        let state = self.lock();
        let job = state
            .jobs
            .get(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        Self::find_recording(&state, &job.request)
            .cloned()
            .map(|output| JobResult {
                job_id: job_id.to_string(),
                output,
            })
            .ok_or_else(|| InferenceError::Provider("no recorded response".to_string()))
    }

    fn cancel(&self, job_id: &str) -> Result<(), InferenceError> {
        let mut state = self.lock();
        let job = state
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?;
        job.cancelled = true;
        Ok(())
    }
}

impl std::fmt::Debug for BYOKProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BYOKProvider")
            .field("config", &self.config)
            .field("credentials", &self.credentials)
            .field("capabilities", &self.capabilities)
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Mixed provider: many backends behind one interface
// ---------------------------------------------------------------------------

/// Presents several backends behind a single [`InferenceProvider`].
///
/// [`MixedProvider::submit`] routes to the first provider that reports the
/// requested capability and remembers which provider owns each job id, so
/// [`MixedProvider::state`], [`MixedProvider::result`] and
/// [`MixedProvider::cancel`] reach the right backend. This is the "one adapter
/// interface" the plan calls for: engine tooling sees a single provider
/// regardless of how many managed, user-supplied or local backends sit behind
/// it.
pub struct MixedProvider {
    providers: Vec<Box<dyn InferenceProvider>>,
    routes: Mutex<HashMap<String, (usize, String)>>,
}

impl MixedProvider {
    /// Build a mixed provider from `providers`, in priority order.
    ///
    /// For each capability the first provider that declares it wins.
    pub fn new(providers: Vec<Box<dyn InferenceProvider>>) -> Self {
        Self {
            providers,
            routes: Mutex::new(HashMap::new()),
        }
    }

    /// The number of wrapped backends.
    pub fn len(&self) -> usize {
        self.providers.len()
    }

    /// Whether the mixed provider wraps no backends.
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }

    fn route_index(&self, capability: Capability) -> Result<usize, InferenceError> {
        self.providers
            .iter()
            .position(|provider| provider.capabilities().contains(&capability))
            .ok_or(InferenceError::CapabilityUnavailable(capability))
    }

    fn provider_for_job(
        &self,
        job_id: &str,
    ) -> Result<(&dyn InferenceProvider, String), InferenceError> {
        let (index, backend_id) = {
            let routes = self
                .routes
                .lock()
                .expect("mixed provider route lock poisoned");
            routes
                .get(job_id)
                .cloned()
                .ok_or_else(|| InferenceError::JobNotFound(job_id.to_string()))?
        };
        match self.providers.get(index) {
            Some(provider) => Ok((&**provider, backend_id)),
            None => Err(InferenceError::JobNotFound(job_id.to_string())),
        }
    }
}

impl InferenceProvider for MixedProvider {
    fn capabilities(&self) -> Vec<Capability> {
        let mut union: Vec<Capability> = Vec::new();
        for provider in &self.providers {
            for capability in provider.capabilities() {
                if !union.contains(&capability) {
                    union.push(capability);
                }
            }
        }
        union
    }

    fn submit(
        &self,
        capability: Capability,
        request: serde_json::Value,
    ) -> Result<String, InferenceError> {
        let index = self.route_index(capability)?;
        let backend_id = self.providers[index].submit(capability, request)?;
        // Backend IDs are unique only within the issuing provider.
        let job_id = format!("{index}:{backend_id}");
        self.routes
            .lock()
            .expect("mixed provider route lock poisoned")
            .insert(job_id.clone(), (index, backend_id));
        Ok(job_id)
    }

    fn state(&self, job_id: &str) -> Result<JobState, InferenceError> {
        let (provider, backend_id) = self.provider_for_job(job_id)?;
        provider.state(&backend_id)
    }

    fn result(&self, job_id: &str) -> Result<JobResult, InferenceError> {
        let (provider, backend_id) = self.provider_for_job(job_id)?;
        let mut result = provider.result(&backend_id)?;
        result.job_id = job_id.to_string();
        Ok(result)
    }

    fn cancel(&self, job_id: &str) -> Result<(), InferenceError> {
        let (provider, backend_id) = self.provider_for_job(job_id)?;
        provider.cancel(&backend_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_inference::Capability;
    use serde_json::json;

    // -- RecordedProvider --------------------------------------------------

    #[test]
    fn recorded_capabilities_are_reported() {
        let provider = RecordedProvider::new(vec![Capability::Text, Capability::Image]);
        assert_eq!(
            provider.capabilities(),
            vec![Capability::Text, Capability::Image]
        );
    }

    #[test]
    fn recorded_submit_rejects_unavailable_capability() {
        let provider = RecordedProvider::new(vec![Capability::Text]);
        let err = provider.submit(Capability::Image, json!({})).unwrap_err();
        assert!(matches!(
            err,
            InferenceError::CapabilityUnavailable(Capability::Image)
        ));
    }

    #[test]
    fn recorded_state_is_succeeded_when_recording_exists() {
        let mut provider = RecordedProvider::new(vec![Capability::Text]);
        provider.record(json!({"prompt": "hi"}), json!({"text": "hello"}));

        let job = provider
            .submit(Capability::Text, json!({"prompt": "hi"}))
            .unwrap();
        assert_eq!(provider.state(&job).unwrap(), JobState::Succeeded);
    }

    #[test]
    fn recorded_state_is_failed_when_no_recording_exists() {
        let provider = RecordedProvider::new(vec![Capability::Text]);
        // No recordings at all.
        let job = provider
            .submit(Capability::Text, json!({"prompt": "unrecorded"}))
            .unwrap();
        assert!(matches!(
            provider.state(&job).unwrap(),
            JobState::Failed { .. }
        ));
    }

    #[test]
    fn recorded_result_returns_recorded_response() {
        let mut provider = RecordedProvider::new(vec![Capability::Text]);
        provider.record(json!({"prompt": "hi"}), json!({"text": "hello"}));

        let job = provider
            .submit(Capability::Text, json!({"prompt": "hi"}))
            .unwrap();
        let result = provider.result(&job).unwrap();
        assert_eq!(result.job_id, job);
        assert_eq!(result.output, json!({"text": "hello"}));
    }

    #[test]
    fn recorded_result_errors_without_recording() {
        let provider = RecordedProvider::new(vec![Capability::Text]);
        let job = provider
            .submit(Capability::Text, json!({"prompt": "none"}))
            .unwrap();
        let err = provider.result(&job).unwrap_err();
        assert!(matches!(err, InferenceError::Provider(_)));
    }

    #[test]
    fn recorded_cancel_flips_state_and_blocks_result() {
        let mut provider = RecordedProvider::new(vec![Capability::Text]);
        provider.record(json!({"prompt": "hi"}), json!({"text": "hello"}));

        let job = provider
            .submit(Capability::Text, json!({"prompt": "hi"}))
            .unwrap();
        // Succeeded before cancel...
        assert_eq!(provider.state(&job).unwrap(), JobState::Succeeded);
        // ...but cancel wins afterwards.
        provider.cancel(&job).unwrap();
        assert_eq!(provider.state(&job).unwrap(), JobState::Cancelled);
        assert!(matches!(
            provider.result(&job).unwrap_err(),
            InferenceError::Provider(_)
        ));
    }

    #[test]
    fn recorded_job_not_found() {
        let provider = RecordedProvider::new(vec![Capability::Text]);
        assert!(matches!(
            provider.state("nope").unwrap_err(),
            InferenceError::JobNotFound(id) if id == "nope"
        ));
        assert!(matches!(
            provider.result("nope").unwrap_err(),
            InferenceError::JobNotFound(_)
        ));
        assert!(matches!(
            provider.cancel("nope").unwrap_err(),
            InferenceError::JobNotFound(_)
        ));
    }

    #[test]
    fn recorded_job_ids_are_unique() {
        let provider = RecordedProvider::new(vec![Capability::Text]);
        let a = provider.submit(Capability::Text, json!({})).unwrap();
        let b = provider.submit(Capability::Text, json!({})).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn recorded_count_reflects_recordings() {
        let mut provider = RecordedProvider::new(vec![Capability::Text]);
        assert_eq!(provider.recording_count(), 0);
        provider.record(json!({"a": 1}), json!({"ok": true}));
        provider.record(json!({"b": 2}), json!({"ok": true}));
        assert_eq!(provider.recording_count(), 2);
    }

    // -- FakeProvider ------------------------------------------------------

    #[test]
    fn fake_capabilities_are_reported() {
        let provider = FakeProvider::new(vec![Capability::Image], 1, json!({}));
        assert_eq!(provider.capabilities(), vec![Capability::Image]);
    }

    #[test]
    fn fake_submit_rejects_unavailable_capability() {
        let provider = FakeProvider::new(vec![Capability::Text], 1, json!({}));
        let err = provider.submit(Capability::Image, json!({})).unwrap_err();
        assert!(matches!(
            err,
            InferenceError::CapabilityUnavailable(Capability::Image)
        ));
    }

    #[test]
    fn fake_is_running_until_poll_budget_spent() {
        let provider = FakeProvider::new(vec![Capability::Text], 3, json!({"text": "done"}));
        let job = provider
            .submit(Capability::Text, json!({"prompt": "x"}))
            .unwrap();

        // First two polls: still running (budget is 3).
        assert_eq!(provider.state(&job).unwrap(), JobState::Running);
        assert_eq!(provider.state(&job).unwrap(), JobState::Running);
        // Third poll: budget spent, succeeded.
        assert_eq!(provider.state(&job).unwrap(), JobState::Succeeded);
    }

    #[test]
    fn fake_result_returns_output_after_success() {
        let provider = FakeProvider::new(vec![Capability::Text], 1, json!({"text": "done"}));
        let job = provider.submit(Capability::Text, json!({})).unwrap();
        assert_eq!(provider.state(&job).unwrap(), JobState::Succeeded);
        let result = provider.result(&job).unwrap();
        assert_eq!(result.job_id, job);
        assert_eq!(result.output, json!({"text": "done"}));
    }

    #[test]
    fn fake_result_errors_before_success() {
        let provider = FakeProvider::new(vec![Capability::Text], 2, json!({}));
        let job = provider.submit(Capability::Text, json!({})).unwrap();
        // Not polled yet, so not finished.
        assert!(matches!(
            provider.result(&job).unwrap_err(),
            InferenceError::Provider(_)
        ));
        provider.state(&job).unwrap(); // poll 1 of 2
        assert!(matches!(
            provider.result(&job).unwrap_err(),
            InferenceError::Provider(_)
        ));
        provider.state(&job).unwrap(); // poll 2 of 2
        assert!(provider.result(&job).is_ok());
    }

    #[test]
    fn fake_cancel_stops_progress() {
        let provider = FakeProvider::new(vec![Capability::Text], 1, json!({}));
        let job = provider.submit(Capability::Text, json!({})).unwrap();
        provider.cancel(&job).unwrap();
        assert_eq!(provider.state(&job).unwrap(), JobState::Cancelled);
        assert!(matches!(
            provider.result(&job).unwrap_err(),
            InferenceError::Provider(_)
        ));
    }

    #[test]
    fn fake_job_not_found() {
        let provider = FakeProvider::new(vec![Capability::Text], 1, json!({}));
        assert!(matches!(
            provider.state("ghost").unwrap_err(),
            InferenceError::JobNotFound(id) if id == "ghost"
        ));
        assert!(matches!(
            provider.result("ghost").unwrap_err(),
            InferenceError::JobNotFound(_)
        ));
        assert!(matches!(
            provider.cancel("ghost").unwrap_err(),
            InferenceError::JobNotFound(_)
        ));
    }

    #[test]
    fn fake_output_accessor() {
        let provider = FakeProvider::new(vec![Capability::Text], 1, json!({"text": "x"}));
        assert_eq!(provider.output(), &json!({"text": "x"}));
    }

    // -- Providers are Send + Sync (required by the trait) -----------------

    #[test]
    fn providers_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RecordedProvider>();
        assert_send_sync::<FakeProvider>();
        assert_send_sync::<BYOKProvider>();
        assert_send_sync::<MixedProvider>();
    }

    // -- BYOK: user-supplied backend behind the one adapter interface -------

    #[test]
    fn byok_submits_and_resolves_from_recorded_responses() {
        let mut provider = BYOKProvider::new(
            BYOKConfig::new("https://byok.example.com/v1", "model-x"),
            BYOKCredentials::new("secret-key"),
            [Capability::Text],
        );
        let request = json!({"prompt": "describe the car"});
        let response = json!({"text": "a small electric car"});

        let job_id = provider
            .submit(Capability::Text, request.clone())
            .expect("submit");
        // Without a recorded response the job fails rather than hanging.
        assert!(matches!(
            provider.state(&job_id).unwrap(),
            JobState::Failed { .. }
        ));

        provider.record(request, response.clone());
        assert_eq!(provider.state(&job_id).unwrap(), JobState::Succeeded);
        let result = provider.result(&job_id).unwrap();
        assert_eq!(result.output, response);
    }

    #[test]
    fn byok_rejects_missing_endpoint_or_credential() {
        let provider = BYOKProvider::new(
            BYOKConfig::new("", "model-x"),
            BYOKCredentials::new("secret"),
            [Capability::Text],
        );
        assert!(provider
            .submit(Capability::Text, json!({}))
            .map(|id| id.is_empty())
            .is_err());

        let provider = BYOKProvider::new(
            BYOKConfig::new("https://byok.example.com/v1", "model-x"),
            BYOKCredentials::new(""),
            [Capability::Text],
        );
        assert!(provider.submit(Capability::Text, json!({})).is_err());
    }

    #[test]
    fn credentials_stay_out_of_project_files_logs_and_exports() {
        // Logs: the Debug implementation redacts the key, so a log line that
        // prints the provider never contains the secret.
        let provider = BYOKProvider::new(
            BYOKConfig::new("https://byok.example.com/v1", "model-x"),
            BYOKCredentials::new("super-secret-key"),
            [Capability::Text],
        );
        let logged = format!("{provider:?}");
        assert!(!logged.contains("super-secret-key"), "{logged}");
        // The key is shown in redacted form (****<last4>), never in full.
        assert!(logged.contains("****"), "{logged}");

        // Project files / exports: the credential type has no Serialize impl,
        // so it cannot be written into a manifest or an export artifact. The
        // non-secret config can.
        let config = BYOKConfig::new("https://byok.example.com/v1", "model-x");
        let serialized = serde_json::to_string(&config).expect("config serializes");
        assert!(serialized.contains("byok.example.com"));
        assert!(!serialized.contains("super-secret-key"));
    }

    // -- Mixed provider: several backends behind one interface --------------

    #[test]
    fn mixed_provider_routes_to_the_first_capable_backend() {
        // A local RecordedProvider for Text, a BYOK-style backend for Image.
        let mut local = RecordedProvider::new([Capability::Text]);
        local.record(json!({"prompt": "local"}), json!({"text": "from local"}));
        let byok = BYOKProvider::new(
            BYOKConfig::new("https://byok.example.com/v1", "model-x"),
            BYOKCredentials::new("secret"),
            [Capability::Image],
        );

        let mixed = MixedProvider::new(vec![Box::new(local), Box::new(byok)]);
        assert_eq!(mixed.len(), 2);
        assert!(!mixed.is_empty());

        // Text routes to the local backend and resolves from its recording.
        let job_id = mixed
            .submit(Capability::Text, json!({"prompt": "local"}))
            .expect("text routes");
        assert_eq!(mixed.state(&job_id).unwrap(), JobState::Succeeded);
        assert_eq!(
            mixed.result(&job_id).unwrap().output,
            json!({"text": "from local"})
        );

        // Image routes to the BYOK backend; without a recording it fails
        // rather than falling through to the local backend.
        let image_job = mixed
            .submit(Capability::Image, json!({"prompt": "art"}))
            .expect("image routes");
        assert!(matches!(
            mixed.state(&image_job).unwrap(),
            JobState::Failed { .. }
        ));

        // A capability no backend declares is unavailable.
        assert!(matches!(
            mixed.submit(Capability::Embeddings, json!({})),
            Err(InferenceError::CapabilityUnavailable(_))
        ));
    }

    #[test]
    fn mixed_provider_isolates_identical_backend_job_ids() {
        let mut text = RecordedProvider::new([Capability::Text]);
        let mut image = RecordedProvider::new([Capability::Image]);
        text.record(json!({}), json!("text"));
        image.record(json!({}), json!("image"));
        let mixed = MixedProvider::new(vec![Box::new(text), Box::new(image)]);
        let a = mixed.submit(Capability::Text, json!({})).unwrap();
        let b = mixed.submit(Capability::Image, json!({})).unwrap();
        assert_ne!(a, b);
        assert_eq!(mixed.result(&a).unwrap().job_id, a);
        assert_eq!(mixed.result(&a).unwrap().output, json!("text"));
        mixed.cancel(&a).unwrap();
        assert_eq!(mixed.state(&a).unwrap(), JobState::Cancelled);
        assert_eq!(mixed.state(&b).unwrap(), JobState::Succeeded);
    }

    #[test]
    fn local_edit_with_network_denied_uses_recorded_backend() {
        // "Network denied" means the BYOK backend can never resolve: its
        // endpoint is configured but no response was ever recorded. A local
        // edit (a RecordedProvider-backed job) still completes.
        let mut local = RecordedProvider::new([Capability::Tools]);
        let request = json!({"tool": "set_scene"});
        local.record(request.clone(), json!({"ok": true}));

        let mixed = MixedProvider::new(vec![Box::new(local)]);
        let job_id = mixed
            .submit(Capability::Tools, request)
            .expect("local edit submits");
        assert_eq!(mixed.state(&job_id).unwrap(), JobState::Succeeded);
        assert_eq!(mixed.result(&job_id).unwrap().output, json!({"ok": true}));
    }
}
