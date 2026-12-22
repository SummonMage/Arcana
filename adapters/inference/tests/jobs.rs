use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

use arcana_inference_local::jobs::*;
use serde_json::{json, Value};
use uuid::Uuid;

struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("arcana-job-test-{}", Uuid::new_v4()));
        fs::create_dir_all(root.join("project")).unwrap();
        Self { root }
    }

    fn jobs(&self) -> JobStore {
        JobStore::open_with_state(self.root.join("project"), self.root.join("private")).unwrap()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Default)]
struct Probe {
    calls: AtomicUsize,
    lose_reply: bool,
    accepted: Mutex<Option<(String, Value)>>,
    done: bool,
}

impl InferenceProvider for Probe {
    fn capabilities(&self) -> Vec<Capability> {
        self.calls.fetch_add(1, Relaxed);
        vec![Capability::Image]
    }

    fn submit(&self, _: Capability, _: Value) -> Result<String, InferenceError> {
        panic!("the store must use its stable client reference")
    }

    fn submit_with_id(
        &self,
        id: &str,
        _: Capability,
        request: Value,
    ) -> Result<String, InferenceError> {
        self.calls.fetch_add(1, Relaxed);
        let previous = self.accepted.lock().unwrap().replace((id.into(), request));
        assert!(previous.is_none(), "duplicate submission");
        if self.lose_reply {
            Err(InferenceError::Provider("lost submit receipt".into()))
        } else {
            Ok("generated-asset".into())
        }
    }

    fn recover_submission(&self, id: &str) -> Result<String, InferenceError> {
        self.calls.fetch_add(1, Relaxed);
        if self
            .accepted
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(seen, _)| seen == id)
        {
            Ok("generated-asset".into())
        } else {
            Err(InferenceError::JobNotFound(id.into()))
        }
    }

    fn state(&self, id: &str) -> Result<JobState, InferenceError> {
        self.calls.fetch_add(1, Relaxed);
        assert_eq!(id, "generated-asset");
        Ok(if self.done {
            JobState::Succeeded
        } else {
            JobState::Running
        })
    }

    fn result(&self, id: &str) -> Result<JobResult, InferenceError> {
        self.calls.fetch_add(1, Relaxed);
        assert_eq!(id, "generated-asset");
        Ok(JobResult {
            job_id: id.into(),
            output: json!({"bytes":[1, 2], "seed": 42}),
        })
    }

    fn cancel(&self, id: &str) -> Result<(), InferenceError> {
        self.calls.fetch_add(1, Relaxed);
        assert_eq!(id, "generated-asset");
        Ok(())
    }
}

fn external() -> JobPlan {
    JobPlan {
        capability: Capability::Image,
        prompt: "Make a banner".into(),
        context: vec![ContextPreview {
            label: "palette".into(),
            text: "red".into(),
        }],
        provider: ProviderChoice::External("image-provider/model-v2".into()),
        budget_micros: 20_000,
    }
}

#[test]
fn approval_is_exact_offline_denies_external_and_only_preview_leaves() {
    let ws = Workspace::new();
    fs::write(ws.root.join("project/private.txt"), "must not be sent").unwrap();
    let store = ws.jobs();
    let plan = external();
    let provider = &plan.provider;
    let backend = Probe::default();
    let job = store.enqueue(plan.clone()).unwrap();
    assert_eq!(job.status, JobStatus::AwaitingApproval);
    assert!(matches!(
        store.advance(&job.id, provider, &backend),
        Err(JobError::ApprovalRequired)
    ));
    for changed_plan in [
        JobPlan {
            budget_micros: plan.budget_micros + 1,
            ..plan.clone()
        },
        JobPlan {
            context: vec![],
            ..plan.clone()
        },
        JobPlan {
            provider: ProviderChoice::External("other".into()),
            ..plan.clone()
        },
        JobPlan {
            prompt: "Different prompt".into(),
            ..plan.clone()
        },
    ] {
        assert!(matches!(
            store.approve(&job.id, &changed_plan.approval()),
            Err(JobError::ApprovalMismatch)
        ));
    }
    assert_eq!(
        store.approve(&job.id, &plan.approval()).unwrap().status,
        JobStatus::Ready
    );
    assert!(matches!(
        store.advance(&job.id, &ProviderChoice::External("other".into()), &backend),
        Err(JobError::ProviderMismatch)
    ));
    assert!(matches!(
        store.advance_offline(&job.id, provider, &backend),
        Err(JobError::Offline)
    ));
    assert_eq!(backend.calls.load(Relaxed), 0);
    assert!(matches!(
        store.advance(&job.id, provider, &backend).unwrap().status,
        JobStatus::Polling { .. }
    ));
    let accepted = backend.accepted.lock().unwrap();
    assert_eq!(
        accepted.as_ref().unwrap().1,
        json!({
            "prompt": "Make a banner",
            "context": [{"label": "palette", "text": "red"}],
            "budget_micros": 20_000
        })
    );
    assert_eq!(fs::read_dir(ws.root.join("project")).unwrap().count(), 1);
}

#[test]
fn lost_receipt_is_recovered_and_recorded_response_never_calls_backend_again() {
    let ws = Workspace::new();
    let store = ws.jobs();
    let plan = external();
    let provider = &plan.provider;
    let mut backend = Probe {
        lose_reply: true,
        ..Probe::default()
    };
    let job = store.enqueue(plan.clone()).unwrap();
    store.approve(&job.id, &plan.approval()).unwrap();
    assert!(matches!(
        store.advance(&job.id, provider, &backend),
        Err(JobError::Inference(_))
    ));
    drop(store);

    let store = ws.jobs();
    assert_eq!(store.job(&job.id).unwrap().status, JobStatus::Submitting);
    let unknown_backend = Probe::default();
    assert!(matches!(
        store.advance(&job.id, provider, &unknown_backend),
        Err(JobError::UncertainSubmission { .. })
    ));
    assert!(unknown_backend.accepted.lock().unwrap().is_none());
    let polling = store.advance(&job.id, provider, &backend).unwrap();
    assert_eq!(
        polling.status,
        JobStatus::Polling {
            provider_job_id: "generated-asset".into()
        }
    );
    assert_eq!(store.advance(&job.id, provider, &backend).unwrap(), polling);
    drop(store);

    backend.done = true;
    let recorded = ws.jobs().advance(&job.id, provider, &backend).unwrap();
    let JobStatus::Recorded { result } = &recorded.status else {
        panic!("missing result")
    };
    assert_eq!(result.output, json!({"bytes":[1, 2], "seed": 42}));
    let calls = backend.calls.load(Relaxed);
    assert_eq!(
        ws.jobs()
            .advance_offline(&job.id, provider, &backend)
            .unwrap(),
        recorded
    );
    assert_eq!(ws.jobs().jobs().unwrap(), [recorded]);
    assert_eq!(backend.calls.load(Relaxed), calls);
}

#[test]
fn cancellation_unavailable_route_and_offline_fixture_leave_no_external_calls() {
    let ws = Workspace::new();
    let store = ws.jobs();
    let external = external();
    let backend = Probe::default();
    let rejected = store.enqueue(external.clone()).unwrap();
    assert_eq!(
        store.cancel(&rejected.id).unwrap().status,
        JobStatus::Cancelled
    );
    assert_eq!(
        store
            .advance(&rejected.id, &external.provider, &backend)
            .unwrap()
            .status,
        JobStatus::Cancelled
    );
    assert_eq!(backend.calls.load(Relaxed), 0);

    let plan = JobPlan {
        capability: Capability::Text,
        provider: ProviderChoice::Local("offline-fixture-v1".into()),
        context: vec![],
        budget_micros: 0,
        ..external
    };
    let job = store.enqueue(plan.clone()).unwrap();
    assert_eq!(job.status, JobStatus::Ready);
    assert!(matches!(
        store.advance_offline(&job.id, &plan.provider, &backend),
        Err(JobError::Inference(InferenceError::CapabilityUnavailable(
            Capability::Text
        )))
    ));
    assert_eq!(store.job(&job.id).unwrap().status, JobStatus::Ready);
    let output = json!({"text": "local response"});
    let fixture = FixtureProvider::new([Capability::Text], output.clone());
    let polling = store
        .advance_offline(&job.id, &plan.provider, &fixture)
        .unwrap();
    assert!(matches!(polling.status, JobStatus::Polling { .. }));
    drop(store);
    let fixture = FixtureProvider::new([Capability::Text], output.clone());
    assert_eq!(
        ws.jobs()
            .advance_offline(&job.id, &plan.provider, &fixture)
            .unwrap()
            .status,
        JobStatus::Recorded {
            result: JobResult {
                job_id: job.id,
                output
            }
        }
    );
}
