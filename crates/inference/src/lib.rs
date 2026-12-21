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

    /// Poll a job's current state.
    fn state(&self, job_id: &str) -> Result<JobState, InferenceError>;

    /// Fetch the result of a succeeded job.
    fn result(&self, job_id: &str) -> Result<JobResult, InferenceError>;

    /// Cancel a running or submitted job.
    fn cancel(&self, job_id: &str) -> Result<(), InferenceError>;
}

/// A job queue shared by engine tooling and editor features. Keeps
/// bookkeeping (ids, states) independent of the provider implementation.
#[derive(Debug, Default)]
pub struct JobQueue {
    next_id: u64,
}

impl JobQueue {
    /// Allocate a new job id.
    pub fn next_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}-{}", self.next_id)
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
}
