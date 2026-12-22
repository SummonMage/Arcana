use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use arcana_inference::{Capability, InferenceError, InferenceProvider, JobResult, JobState};
use arcana_inference_local::jobs::{atomic_write, create_private_dir, lock_file};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{mage_drive, Drive};

#[derive(Debug, Deserialize, Serialize)]
enum Receipt {
    Started,
    Complete(serde_json::Value),
    Failed(String),
}

/// A MAGE drive with a private, durable response spool. Reopening with the
/// same directory keeps completed provider replies even if Studio had not
/// yet recorded them. If the process died mid-stream, MAGE has no remote
/// retrieval API for that turn: report interruption, never rerun it blindly.
pub struct DurableMageProvider {
    root: PathBuf,
    capabilities: Vec<Capability>,
    drive: Drive,
}

impl DurableMageProvider {
    /// Build a single-step, tool-free text route using host-local endpoint,
    /// model and credential selection. The SDK rejects remote endpoints
    /// unless the `cloud` feature is enabled.
    pub fn for_preview(
        root: impl AsRef<Path>,
        protocol: mage_core::Provider,
        config: &arcana_inference_local::BYOKConfig,
        credentials: Option<&arcana_inference_local::BYOKCredentials>,
    ) -> Result<Self, InferenceError> {
        let root = root.as_ref();
        let workspace = root.join("workspace");
        create_private_dir(&workspace).map_err(provider_error)?;
        let mut builder = mage_core::Mage::builder()
            .workspace(workspace)
            .provider(protocol)
            .base_url(&config.endpoint)
            .model(&config.model)
            .max_steps(1);
        if let Some(credentials) = credentials {
            builder = builder.api_key(credentials.api_key());
        }
        let mage = builder.build().map_err(provider_error)?;
        Self::new(root, mage, [Capability::Text]).map_err(provider_error)
    }

    /// `root` must be private per-user state for this configured route, not a
    /// checkout. The host must configure the engine with no workspace or host
    /// tools when using it for a preview-only request.
    pub fn new(
        root: impl AsRef<Path>,
        mage: mage_core::Mage,
        capabilities: impl IntoIterator<Item = Capability>,
    ) -> io::Result<Self> {
        Self::with_drive(root, capabilities, mage_drive(mage))
    }

    pub fn with_drive(
        root: impl AsRef<Path>,
        capabilities: impl IntoIterator<Item = Capability>,
        drive: Drive,
    ) -> io::Result<Self> {
        create_private_dir(root.as_ref())?;
        let root = root.as_ref().canonicalize()?;
        #[cfg(unix)]
        if let Some(parent) = root.parent() {
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(Self {
            root,
            capabilities: capabilities.into_iter().collect(),
            drive,
        })
    }

    fn paths(&self, id: &str) -> Result<(PathBuf, PathBuf), InferenceError> {
        let id = Uuid::parse_str(id).map_err(|_| InferenceError::JobNotFound(id.to_string()))?;
        Ok((
            self.root.join(format!("{id}.json")),
            self.root.join(format!("{id}.lock")),
        ))
    }

    fn read(path: &Path, job_id: &str) -> Result<Receipt, InferenceError> {
        let bytes = fs::read(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => InferenceError::JobNotFound(job_id.to_string()),
            _ => provider_error(e),
        })?;
        serde_json::from_slice(&bytes).map_err(provider_error)
    }

    fn write(path: &Path, receipt: &Receipt) -> Result<(), InferenceError> {
        let bytes = serde_json::to_vec(receipt).map_err(provider_error)?;
        atomic_write(path, &bytes).map_err(provider_error)
    }
}

fn provider_error(error: impl std::fmt::Display) -> InferenceError {
    InferenceError::Provider(error.to_string())
}

impl InferenceProvider for DurableMageProvider {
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
        request: serde_json::Value,
    ) -> Result<String, InferenceError> {
        if !self.capabilities.contains(&capability) {
            return Err(InferenceError::CapabilityUnavailable(capability));
        }
        let (receipt, lease) = self.paths(client_id)?;
        // Serialize receipt creation independently of the per-worker lock.
        // Duplicate callers see the durable receipt rather than queuing a turn.
        let _submit = lock_file(&self.root.join(".submit.lock")).map_err(provider_error)?;
        match Self::read(&receipt, client_id) {
            Ok(_) => return Ok(client_id.to_string()),
            Err(InferenceError::JobNotFound(_)) => {}
            Err(error) => return Err(error),
        }
        let worker = lock_file(&lease).map_err(provider_error)?;
        Self::write(&receipt, &Receipt::Started)?;
        let drive = self.drive.clone();
        std::thread::Builder::new()
            .name("arcana-mage-inference".into())
            .spawn(move || {
                let _worker = worker;
                let outcome = match drive(&request) {
                    Ok(output) => Receipt::Complete(output),
                    Err(reason) => Receipt::Failed(reason),
                };
                // If the disk write fails, Started remains authoritative.
                // A poll reports interruption once the worker lease expires.
                let _ = Self::write(&receipt, &outcome);
            })
            .map_err(provider_error)?;
        Ok(client_id.to_string())
    }

    fn recover_submission(&self, client_id: &str) -> Result<String, InferenceError> {
        let (receipt, _) = self.paths(client_id)?;
        Self::read(&receipt, client_id)?;
        Ok(client_id.to_string())
    }

    fn state(&self, job_id: &str) -> Result<JobState, InferenceError> {
        let (receipt, lease) = self.paths(job_id)?;
        let mut latest = Self::read(&receipt, job_id)?;
        if matches!(latest, Receipt::Started) {
            let file = fs::File::open(lease).map_err(provider_error)?;
            match file.try_lock() {
                Ok(()) => latest = Self::read(&receipt, job_id)?,
                Err(fs::TryLockError::WouldBlock) => return Ok(JobState::Running),
                Err(fs::TryLockError::Error(error)) => return Err(provider_error(error)),
            }
        }
        Ok(match latest {
            Receipt::Complete(_) => JobState::Succeeded,
            Receipt::Failed(reason) => JobState::Failed { reason },
            Receipt::Started => JobState::Failed {
                reason: "MAGE turn was interrupted without a recorded response; not retried".into(),
            },
        })
    }

    fn result(&self, job_id: &str) -> Result<JobResult, InferenceError> {
        let (receipt, _) = self.paths(job_id)?;
        match Self::read(&receipt, job_id)? {
            Receipt::Complete(output) => Ok(JobResult {
                job_id: job_id.to_string(),
                output,
            }),
            _ => Err(provider_error("no completed MAGE response for this job")),
        }
    }

    fn cancel(&self, _job_id: &str) -> Result<(), InferenceError> {
        Err(provider_error(
            "durable MAGE turns do not support confirmed remote cancellation",
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use arcana_inference_local::jobs::{JobPlan, JobStatus, JobStore, ProviderChoice};
    use serde_json::json;

    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("arcana-mage-test-{}", Uuid::new_v4())))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn studio_restart_recovers_spooled_reply_without_a_second_mage_turn() {
        let dir = Temp::new();
        let project = dir.0.join("project");
        fs::create_dir_all(&project).unwrap();
        let state = dir.0.join("state");
        let spool = state.join("mage");
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let drive: Drive = Arc::new(move |request| {
            count.fetch_add(1, Relaxed);
            assert_eq!(request["prompt"], "Write a name");
            Ok(json!({ "text": "Aster" }))
        });
        let backend = DurableMageProvider::with_drive(&spool, [Capability::Text], drive).unwrap();
        let store = JobStore::open_with_state(&project, &state).unwrap();
        let plan = JobPlan {
            capability: Capability::Text,
            prompt: "Write a name".into(),
            context: vec![],
            provider: ProviderChoice::Local("mage-fixture-v1".into()),
            budget_micros: 0,
        };
        let job = store.enqueue(plan.clone()).unwrap();
        assert!(matches!(
            store
                .advance_offline(&job.id, &plan.provider, &backend)
                .unwrap()
                .status,
            JobStatus::Polling { .. }
        ));
        let deadline = Instant::now() + Duration::from_secs(2);
        while backend.state(&job.id).unwrap() == JobState::Running {
            assert!(Instant::now() < deadline, "MAGE fixture did not complete");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(backend);
        drop(store);

        let backend = DurableMageProvider::with_drive(
            &spool,
            [Capability::Text],
            Arc::new(|_| panic!("durable reply must not call the MAGE drive again")),
        )
        .unwrap();
        assert_eq!(backend.recover_submission(&job.id).unwrap(), job.id);
        assert_eq!(
            backend
                .submit_with_id(&job.id, Capability::Text, json!({}))
                .unwrap(),
            job.id
        );
        let store = JobStore::open_with_state(&project, &state).unwrap();
        let recorded = store
            .advance_offline(&job.id, &plan.provider, &backend)
            .unwrap();
        assert_eq!(
            recorded.status,
            JobStatus::Recorded {
                result: JobResult {
                    job_id: job.id.clone(),
                    output: json!({"text": "Aster"})
                }
            }
        );
        fs::remove_file(spool.join(format!("{}.json", job.id))).unwrap();
        assert_eq!(
            store
                .advance_offline(&job.id, &plan.provider, &backend)
                .unwrap(),
            recorded
        );
        assert_eq!(calls.load(Relaxed), 1);
    }

    #[test]
    fn orphaned_receipt_reports_interruption_without_restarting_a_turn() {
        let dir = Temp::new();
        let backend = DurableMageProvider::with_drive(
            &dir.0,
            [Capability::Text],
            Arc::new(|_| panic!("uncertain turn must not be retried")),
        )
        .unwrap();
        let id = Uuid::new_v4().to_string();
        let (receipt, lease) = backend.paths(&id).unwrap();
        let _abandoned = lock_file(&lease).unwrap();
        DurableMageProvider::write(&receipt, &Receipt::Started).unwrap();
        assert_eq!(backend.state(&id).unwrap(), JobState::Running);
        drop(_abandoned);
        assert_eq!(backend.recover_submission(&id).unwrap(), id);
        assert!(matches!(
            backend.state(&id).unwrap(),
            JobState::Failed { reason } if reason.contains("interrupted")
        ));
        assert_eq!(
            backend
                .submit_with_id(&id, Capability::Text, json!({}))
                .unwrap(),
            id
        );
        assert!(backend.result(&id).is_err());
    }
}
