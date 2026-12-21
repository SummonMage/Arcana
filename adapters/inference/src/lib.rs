//! Local recorded/fake inference provider adapter.
//!
//! This crate provides two [`InferenceProvider`] implementations used in
//! development, testing and headless operation:
//!
//! * [`RecordedProvider`] — answers jobs synchronously from a recorded map of
//!   request → response JSON. `submit` accepts any request; the job's state is
//!   `Succeeded` when a recording exists for the submitted request and
//!   `Failed` otherwise.
//! * [`FakeProvider`] — succeeds only after N polls of `state`, exercising the
//!   non-blocking submit/poll/result lifecycle without real compute.
//!
//! Both providers are cheap clones behind a `Mutex` and are `Send + Sync`, as
//! the [`InferenceProvider`] contract requires.

use std::collections::HashMap;
use std::sync::Mutex;

use arcana_inference::{
    Capability, InferenceError, InferenceProvider, JobQueue, JobResult, JobState,
};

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
    }
}
