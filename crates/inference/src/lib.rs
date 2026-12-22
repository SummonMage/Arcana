//! Inference provider adapters and job handling.
//!
//! The provider trait here is the seam the plan describes: engine tooling and
//! MAGE sit behind the same `InferenceProvider` interface, so the editor can
//! call a local model or an external agent with identical plumbing.
//! Simulation never waits on inference.

use serde::{Deserialize, Serialize};

/// Capability a provider declares, so the engine can skip unavailable tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    /// Text generation / chat.
    Text,
    /// Tool calls against the project API.
    Tools,
    /// Image generation.
    Image,
    /// Embeddings.
    Embeddings,
}

/// One job submitted to a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// Provider-unique job id.
    pub id: String,
    /// Capability the job exercises.
    pub capability: Capability,
    /// Free-form request payload.
    pub request: serde_json::Value,
    /// Current lifecycle state.
    pub state: JobState,
}

/// Job lifecycle. Jobs never block simulation; the engine polls state.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Submitted,
    Running,
    Succeeded,
    Failed { reason: String },
    Cancelled,
}

/// Provider errors.
#[derive(Debug, thiserror::Error)]
pub enum InferenceError {
    #[error("capability unavailable: {0:?}")]
    CapabilityUnavailable(Capability),
    #[error("provider error: {0}")]
    Provider(String),
    #[error("job not found: {0}")]
    JobNotFound(String),
}

/// Results of a finished job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobResult {
    pub job_id: String,
    pub output: serde_json::Value,
}

/// An inference backend. Implementations must be non-blocking: `submit`
/// returns immediately and work happens in the background.
pub trait InferenceProvider: Send + Sync {
    /// Capabilities this provider implements.
    fn capabilities(&self) -> Vec<Capability>;

    /// Submit a job; returns its id. Never blocks on the model.
    fn submit(
        &self,
        capability: Capability,
        request: serde_json::Value,
    ) -> Result<String, InferenceError>;

    /// Submit with a stable client reference. Backends which can recover an
    /// interrupted submission persist or forward this reference before starting
    /// work. Legacy backends may ignore it; they cannot recover unknown submits.
    fn submit_with_id(
        &self,
        _client_id: &str,
        capability: Capability,
        request: serde_json::Value,
    ) -> Result<String, InferenceError> {
        self.submit(capability, request)
    }

    /// Look up a prior submission when its receipt never reached the caller.
    /// This must not start new work. An unknown reference remains ambiguous;
    /// the caller must not automatically submit it again.
    fn recover_submission(&self, client_id: &str) -> Result<String, InferenceError> {
        Err(InferenceError::JobNotFound(client_id.to_string()))
    }

    /// Poll a job's current state.
    fn state(&self, job_id: &str) -> Result<JobState, InferenceError>;

    /// Fetch the result of a succeeded job.
    fn result(&self, job_id: &str) -> Result<JobResult, InferenceError>;

    /// Cancel a running or submitted job.
    fn cancel(&self, job_id: &str) -> Result<(), InferenceError>;
}

/// A job queue shared by engine tooling and editor features. Keeps
/// bookkeeping (ids, states) independent of the provider implementation.
///
/// The queue serializes to JSON so its bookkeeping can be stored and resumed
/// after an interruption: a queue reloaded from storage continues the id
/// sequence instead of restarting it, so resumed jobs never collide with ids
/// handed out before the interruption.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct JobQueue {
    #[serde(default)]
    next_id: u64,
}

impl JobQueue {
    /// Allocate a new job id.
    pub fn next_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}-{}", self.next_id)
    }

    /// Serialize the queue's bookkeeping to JSON text for storage.
    ///
    /// Pair with [`JobQueue::from_json`] to resume a queue after an
    /// interruption.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Resume a queue from JSON text previously produced by
    /// [`JobQueue::to_json`].
    ///
    /// Text written before the `next_id` field existed (or any text missing
    /// it) resumes from zero.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// The highest id this queue has handed out (`0` for a fresh queue).
    pub fn allocated(&self) -> u64 {
        self.next_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_queue_ids_are_unique() {
        let mut q = JobQueue::default();
        let a = q.next_id("job");
        let b = q.next_id("job");
        assert_ne!(a, b);
        assert!(a.starts_with("job-"));
    }

    #[test]
    fn job_queue_resumes_from_storage_after_interruption() {
        let mut queue = JobQueue::default();
        let first = queue.next_id("job");
        let second = queue.next_id("job");
        assert_eq!(first, "job-1");
        assert_eq!(second, "job-2");

        // An interruption: persist the bookkeeping, then resume from storage.
        let stored = queue.to_json().expect("queue serializes");

        let mut resumed = JobQueue::from_json(&stored).expect("queue resumes");
        assert_eq!(resumed.allocated(), 2, "resumed queue knows its history");

        // Resumed ids continue the sequence and never reuse pre-interruption
        // ids.
        let third = resumed.next_id("job");
        assert_eq!(third, "job-3");
        assert_ne!(first, third);
        assert_ne!(second, third);
    }

    #[test]
    fn job_queue_resumes_from_empty_storage_as_fresh() {
        // Storage written without the counter (or empty) resumes from zero.
        let mut resumed = JobQueue::from_json("{}").expect("empty json resumes");
        assert_eq!(resumed.allocated(), 0);
        assert_eq!(resumed.next_id("job"), "job-1");
    }
}
