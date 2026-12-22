//! Private, restart-safe job records. A provider never receives the project
//! path or files from this module; it receives the prompt and literal previews
//! from the approved plan only.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub use arcana_inference::{Capability, InferenceError, InferenceProvider, JobResult, JobState};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// An exact, locally configured provider/model route, not an endpoint or key
/// supplied by a project. The caller must bind the name to the configured
/// backend (and use a new name if its endpoint/model changes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderChoice {
    Local(String),
    External(String),
}

/// A selected literal excerpt. `label` is also transmitted on approval; it
/// does not cause the adapter to open a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextPreview {
    pub label: String,
    pub text: String,
}

/// Immutable dispatch preview. Currency microunits are interpreted by the
/// selected route (Studio uses USD). Budget is authorization, not a quote
/// or a guarantee of enforcement by a third-party backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPlan {
    pub capability: Capability,
    pub prompt: String,
    pub context: Vec<ContextPreview>,
    pub provider: ProviderChoice,
    pub budget_micros: u64,
}

impl JobPlan {
    /// Bind confirmation to everything displayed, including prompt, capability,
    /// exact excerpts, provider, and spend. Editing any requires a new plan.
    pub fn approval(&self) -> Approval {
        Approval(self.clone())
    }

    fn needs_approval(&self) -> bool {
        matches!(self.provider, ProviderChoice::External(_))
            || !self.context.is_empty()
            || self.budget_micros != 0
    }

    fn request(&self) -> serde_json::Value {
        serde_json::json!({
            "prompt": self.prompt,
            "context": self.context,
            "budget_micros": self.budget_micros,
        })
    }

    fn valid(&self) -> bool {
        let name = match &self.provider {
            ProviderChoice::Local(name) | ProviderChoice::External(name) => name,
        };
        !name.trim().is_empty()
            && !self.prompt.trim().is_empty()
            && self
                .context
                .iter()
                .all(|entry| !entry.label.trim().is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval(JobPlan);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    AwaitingApproval,
    Ready,
    /// A request may already be running. Query by the client ID, never
    /// silently submit again if the provider cannot find it.
    Submitting,
    Polling {
        provider_job_id: String,
    },
    Recorded {
        result: JobResult,
    },
    Failed {
        reason: String,
    },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: String,
    pub plan: JobPlan,
    pub status: JobStatus,
}

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("private inference state: {0}")]
    Io(#[from] io::Error),
    #[error("invalid inference journal: {0}")]
    Json(#[from] serde_json::Error),
    #[error("no per-user state directory is configured")]
    NoStateDirectory,
    #[error("prompt, provider name and context labels must not be blank")]
    InvalidPlan,
    #[error("no inference job with id {0}")]
    Missing(String),
    #[error("approval does not match the exact provider, prompt, context and budget")]
    ApprovalMismatch,
    #[error("this job is not awaiting approval")]
    NotAwaitingApproval,
    #[error("the job needs approval before submission")]
    ApprovalRequired,
    #[error("the configured provider differs from the one in the job preview")]
    ProviderMismatch,
    #[error("offline mode will not contact an external inference provider")]
    Offline,
    #[error("could not recover submission {id}; it will not be resubmitted: {source}")]
    UncertainSubmission { id: String, source: InferenceError },
    #[error("this job may have started; use the approved provider to cancel it")]
    AlreadyStarted,
    #[error("provider returned a different job ID for the result")]
    ResultMismatch,
    #[error(transparent)]
    Inference(#[from] InferenceError),
}

/// A directory of private, atomic job records. The exclusive advisory lock
/// spans each transition, including provider calls, to serialize Studio
/// instances and prevent duplicate submissions.
#[derive(Debug)]
pub struct JobStore {
    dir: PathBuf,
}

impl JobStore {
    /// Open per-user state keyed by the canonical project directory. Prompts,
    /// previews, and results stay outside checkouts, backups and exports.
    pub fn open(project_root: impl AsRef<Path>) -> Result<Self, JobError> {
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
            })
            .ok_or(JobError::NoStateDirectory)?;
        Self::open_with_state(project_root, state.join("arcana/inference"))
    }

    /// Use a caller-supplied per-user state root, not shared project storage.
    pub fn open_with_state(
        project_root: impl AsRef<Path>,
        state_root: impl AsRef<Path>,
    ) -> Result<Self, JobError> {
        let project = fs::canonicalize(project_root)?;
        if !project.is_dir() {
            return Err(io::Error::new(io::ErrorKind::NotADirectory, "project root").into());
        }
        create_private_dir(state_root.as_ref())?;
        let state = fs::canonicalize(state_root)?;
        if state.starts_with(&project) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "inference state must be outside the project checkout",
            )
            .into());
        }
        let key = Sha256::digest(project.as_os_str().as_encoded_bytes());
        let dir = state.join(format!("{key:x}"));
        create_private_dir(&dir)?;
        sync_directory(&state)?;
        Ok(Self { dir })
    }

    pub fn enqueue(&self, plan: JobPlan) -> Result<JobRecord, JobError> {
        if !plan.valid() {
            return Err(JobError::InvalidPlan);
        }
        let _lock = self.lock()?;
        let status = if plan.needs_approval() {
            JobStatus::AwaitingApproval
        } else {
            JobStatus::Ready
        };
        let job = JobRecord {
            id: Uuid::new_v4().to_string(),
            plan,
            status,
        };
        self.save(&job)?;
        Ok(job)
    }

    pub fn jobs(&self) -> Result<Vec<JobRecord>, JobError> {
        let _lock = self.lock()?;
        let mut jobs = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if let Some(id) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".json"))
            {
                jobs.push(self.read(id)?);
            }
        }
        jobs.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(jobs)
    }

    pub fn job(&self, id: &str) -> Result<JobRecord, JobError> {
        let _lock = self.lock()?;
        self.read(id)
    }

    pub fn approve(&self, id: &str, approval: &Approval) -> Result<JobRecord, JobError> {
        let _lock = self.lock()?;
        let mut job = self.read(id)?;
        if job.status != JobStatus::AwaitingApproval {
            return Err(JobError::NotAwaitingApproval);
        }
        if approval.0 != job.plan {
            return Err(JobError::ApprovalMismatch);
        }
        job.status = JobStatus::Ready;
        self.save(&job)?;
        Ok(job)
    }

    /// Reject or abandon a job that has not left the machine.
    pub fn cancel(&self, id: &str) -> Result<JobRecord, JobError> {
        let _lock = self.lock()?;
        let mut job = self.read(id)?;
        match job.status {
            JobStatus::AwaitingApproval | JobStatus::Ready => {
                job.status = JobStatus::Cancelled;
                self.save(&job)?;
            }
            JobStatus::Submitting | JobStatus::Polling { .. } => {
                return Err(JobError::AlreadyStarted);
            }
            JobStatus::Recorded { .. } | JobStatus::Failed { .. } | JobStatus::Cancelled => {}
        }
        Ok(job)
    }

    /// Cancel only after the approved provider acknowledges cancellation. An
    /// uncertain submission must first be recovered with `advance`.
    pub fn cancel_running(
        &self,
        id: &str,
        provider: &ProviderChoice,
        backend: &dyn InferenceProvider,
    ) -> Result<JobRecord, JobError> {
        let _lock = self.lock()?;
        let mut job = self.read(id)?;
        if job.plan.provider != *provider {
            return Err(JobError::ProviderMismatch);
        }
        if let JobStatus::Polling { provider_job_id } = &job.status {
            backend.cancel(provider_job_id)?;
            job.status = JobStatus::Cancelled;
            self.save(&job)?;
            return Ok(job);
        }
        Err(JobError::AlreadyStarted)
    }

    pub fn advance(
        &self,
        id: &str,
        provider: &ProviderChoice,
        backend: &dyn InferenceProvider,
    ) -> Result<JobRecord, JobError> {
        self.advance_inner(id, provider, backend, false)
    }

    pub fn advance_offline(
        &self,
        id: &str,
        provider: &ProviderChoice,
        backend: &dyn InferenceProvider,
    ) -> Result<JobRecord, JobError> {
        self.advance_inner(id, provider, backend, true)
    }

    /// Perform one step, never waiting for generation. A recorded response is
    /// terminal and is returned without touching a backend, even offline.
    fn advance_inner(
        &self,
        id: &str,
        provider: &ProviderChoice,
        backend: &dyn InferenceProvider,
        offline: bool,
    ) -> Result<JobRecord, JobError> {
        let _lock = self.lock()?;
        let mut job = self.read(id)?;
        match job.status {
            JobStatus::Recorded { .. } | JobStatus::Failed { .. } | JobStatus::Cancelled => {
                return Ok(job);
            }
            JobStatus::AwaitingApproval => return Err(JobError::ApprovalRequired),
            _ => {}
        }
        if job.plan.provider != *provider {
            return Err(JobError::ProviderMismatch);
        }
        if offline && matches!(provider, ProviderChoice::External(_)) {
            return Err(JobError::Offline);
        }
        match &job.status {
            JobStatus::Ready => {
                if !backend.capabilities().contains(&job.plan.capability) {
                    return Err(InferenceError::CapabilityUnavailable(job.plan.capability).into());
                }
                // This write MUST precede submission. A crash, lost reply,
                // or write failure later leaves a recoverable client reference.
                job.status = JobStatus::Submitting;
                self.save(&job)?;
                let provider_job_id =
                    backend.submit_with_id(id, job.plan.capability, job.plan.request())?;
                job.status = JobStatus::Polling { provider_job_id };
            }
            JobStatus::Submitting => {
                let provider_job_id = backend.recover_submission(id).map_err(|source| {
                    JobError::UncertainSubmission {
                        id: id.to_string(),
                        source,
                    }
                })?;
                job.status = JobStatus::Polling { provider_job_id };
            }
            JobStatus::Polling { provider_job_id } => {
                job.status = match backend.state(provider_job_id)? {
                    JobState::Submitted | JobState::Running => return Ok(job),
                    JobState::Failed { reason } => JobStatus::Failed { reason },
                    JobState::Cancelled => JobStatus::Cancelled,
                    JobState::Succeeded => {
                        let result = backend.result(provider_job_id)?;
                        if result.job_id != *provider_job_id {
                            return Err(JobError::ResultMismatch);
                        }
                        JobStatus::Recorded { result }
                    }
                };
            }
            _ => unreachable!("handled before provider dispatch"),
        }
        self.save(&job)?;
        Ok(job)
    }

    fn lock(&self) -> io::Result<File> {
        lock_file(&self.dir.join(".lock"))
    }

    fn path(&self, id: &str) -> Result<PathBuf, JobError> {
        if !Uuid::parse_str(id).is_ok_and(|parsed| parsed.hyphenated().to_string() == id) {
            return Err(JobError::Missing(id.to_string()));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    fn read(&self, id: &str) -> Result<JobRecord, JobError> {
        let bytes = fs::read(self.path(id)?).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                JobError::Missing(id.to_string())
            } else {
                error.into()
            }
        })?;
        let job: JobRecord = serde_json::from_slice(&bytes)?;
        if job.id != id || !job.plan.valid() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid job record").into());
        }
        Ok(job)
    }

    fn save(&self, job: &JobRecord) -> Result<(), JobError> {
        atomic_write(&self.path(&job.id)?, &serde_json::to_vec(job)?)?;
        Ok(())
    }
}

/// Directory permissions for private job and provider stores.
#[doc(hidden)]
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

#[doc(hidden)]
pub fn lock_file(path: &Path) -> io::Result<File> {
    let file = private_options()
        .write(true)
        .read(true)
        .create(true)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Write a record atomically; earlier good records survive interrupted writes.
#[doc(hidden)]
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let temp = dir.join(format!(".{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut file = private_options().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        sync_directory(dir)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// No-network fixed-response fixture for testing the full Studio path. The
/// configured response is deterministic for any durable client identifier.
pub struct FixtureProvider {
    capabilities: Vec<Capability>,
    output: serde_json::Value,
}

impl FixtureProvider {
    pub fn new(
        capabilities: impl IntoIterator<Item = Capability>,
        output: serde_json::Value,
    ) -> Self {
        Self {
            capabilities: capabilities.into_iter().collect(),
            output,
        }
    }
}

impl InferenceProvider for FixtureProvider {
    fn capabilities(&self) -> Vec<Capability> {
        self.capabilities.clone()
    }

    fn submit(
        &self,
        capability: Capability,
        request: serde_json::Value,
    ) -> Result<String, InferenceError> {
        self.submit_with_id(&Uuid::new_v4().to_string(), capability, request)
    }

    fn submit_with_id(
        &self,
        client_id: &str,
        capability: Capability,
        _request: serde_json::Value,
    ) -> Result<String, InferenceError> {
        if !self.capabilities.contains(&capability) {
            return Err(InferenceError::CapabilityUnavailable(capability));
        }
        self.recover_submission(client_id)
    }

    fn recover_submission(&self, client_id: &str) -> Result<String, InferenceError> {
        Uuid::parse_str(client_id)
            .map_err(|_| InferenceError::JobNotFound(client_id.to_string()))?;
        Ok(client_id.to_string())
    }

    fn state(&self, job_id: &str) -> Result<JobState, InferenceError> {
        self.recover_submission(job_id)?;
        Ok(JobState::Succeeded)
    }

    fn result(&self, job_id: &str) -> Result<JobResult, InferenceError> {
        Ok(JobResult {
            job_id: self.recover_submission(job_id)?,
            output: self.output.clone(),
        })
    }

    fn cancel(&self, _job_id: &str) -> Result<(), InferenceError> {
        Err(InferenceError::Provider(
            "fixture jobs finish immediately".into(),
        ))
    }
}
