use std::{cell::Cell, fs, path::PathBuf};

use tempfile::TempDir;

use super::*;

const POLICY: Policy = Policy {
    allow_external: true,
    max_credits: 8,
    max_result_bytes: 2048,
};

struct Paths {
    project: TempDir,
    state: TempDir,
}

impl Paths {
    fn new() -> Self {
        let builder = &mut tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        Self {
            project: tempfile::tempdir().unwrap(),
            state: builder.tempdir().unwrap(),
        }
    }

    fn open(&self) -> JobStore {
        JobStore::open(self.project.path(), self.state.path()).unwrap()
    }

    fn record(&self, id: JobId) -> PathBuf {
        let name = format!("{id}.json");
        fs::read_dir(self.state.path())
            .unwrap()
            .map(|entry| entry.unwrap().path().join(&name))
            .find(|record| record.is_file())
            .unwrap()
    }
}

#[derive(Default)]
struct Fixture {
    estimate_calls: Cell<u32>,
    submit_calls: Cell<u32>,
    recover_calls: Cell<u32>,
    cancel_calls: Cell<u32>,
    last_key: Cell<Option<JobId>>,
    lost_submission: bool,
    definite_absence: Cell<bool>,
    lost_cancel: Cell<bool>,
    cancel_pending: Cell<bool>,
    cancel_finished_first: bool,
    wrong_job: Cell<bool>,
    failure: Cell<bool>,
    expired: Cell<bool>,
    credits: Option<u32>,
    bytes: Option<u64>,
    result_bytes: Option<u64>,
    binding: Option<&'static str>,
    local: bool,
    estimate_unavailable: bool,
}

impl Fixture {
    fn remote() -> Token {
        Token::new("fixture_job").unwrap()
    }
}

impl Provider for Fixture {
    fn identity(&self) -> ProviderIdentity {
        ProviderIdentity {
            binding: Token::new(self.binding.unwrap_or("fixture_account")).unwrap(),
            execution: if self.local {
                Execution::Local
            } else {
                Execution::External
            },
        }
    }

    fn estimate(&self, _: &Request) -> Result<Estimate, ProviderError> {
        self.estimate_calls.set(self.estimate_calls.get() + 1);
        if self.estimate_unavailable {
            return Err(ProviderError::EstimateUnavailable);
        }
        Ok(Estimate {
            max_credits: self.credits.unwrap_or(8),
            max_result_bytes: self.bytes.unwrap_or(2048),
        })
    }

    fn submit(&self, key: JobId, _: &Request, approved: Estimate) -> Result<Token, ProviderError> {
        assert_eq!(
            approved,
            Estimate {
                max_credits: 8,
                max_result_bytes: 2048
            }
        );
        self.submit_calls.set(self.submit_calls.get() + 1);
        self.last_key.set(Some(key));
        if self.lost_submission {
            Err(ProviderError::Unavailable)
        } else {
            Ok(Self::remote())
        }
    }

    fn recover(&self, key: JobId) -> Result<Recovery, ProviderError> {
        self.recover_calls.set(self.recover_calls.get() + 1);
        assert_eq!(self.last_key.get(), Some(key));
        Ok(if self.definite_absence.get() {
            Recovery::NotAccepted
        } else if self.recover_calls.get() == 1 {
            Recovery::Unknown
        } else {
            Recovery::Found(Self::remote())
        })
    }

    fn poll(&self, job: &Token) -> Result<Observation, ProviderError> {
        assert_eq!(job, &Self::remote());
        let state = if self.failure.get() {
            RemoteState::Failed
        } else if self.expired.get() {
            RemoteState::Expired
        } else {
            RemoteState::Succeeded(UnapprovedArtifact {
                token: Token::new("unapproved_artifact").unwrap(),
                kind: AssetKind::Model,
                bytes: self.result_bytes.unwrap_or(1500),
            })
        };
        let job = if self.wrong_job.get() {
            Token::new("wrong").unwrap()
        } else {
            job.clone()
        };
        Ok(Observation { job, state })
    }

    fn cancel(&self, job: &Token) -> Result<Observation, ProviderError> {
        assert_eq!(job, &Self::remote());
        self.cancel_calls.set(self.cancel_calls.get() + 1);
        if self.lost_cancel.replace(false) {
            return Err(ProviderError::Unavailable);
        }
        if self.cancel_finished_first {
            return self.poll(job);
        }
        let state = if self.cancel_pending.replace(false) {
            RemoteState::Running
        } else {
            RemoteState::Cancelled
        };
        Ok(Observation {
            job: job.clone(),
            state,
        })
    }
}

fn request() -> Request {
    Request {
        kind: AssetKind::Model,
        prompt: "A lichen-covered rock".into(),
    }
}

fn ready(host: &Host<'_>, id: JobId) {
    let review = host.prepare(id, request()).unwrap();
    host.approve(&review).unwrap();
}

#[test]
fn external_opt_in_scoped_consent_and_enforceable_limits() {
    let paths = Paths::new();
    let store = paths.open();
    let id = JobId::new_v4();
    let provider = Fixture::default();
    let offline = Host::new(
        &store,
        &provider,
        Policy {
            allow_external: false,
            ..POLICY
        },
    );
    assert!(matches!(
        offline.prepare(id, request()),
        Err(Error::ExternalDisabled)
    ));
    assert_eq!(provider.estimate_calls.get(), 0);

    for fixture in [
        Fixture {
            credits: Some(9),
            ..Fixture::default()
        },
        Fixture {
            bytes: Some(2049),
            ..Fixture::default()
        },
        Fixture {
            bytes: Some(0),
            ..Fixture::default()
        },
    ] {
        let host = Host::new(&store, &fixture, POLICY);
        assert!(matches!(
            host.prepare(id, request()),
            Err(Error::OutsideBudget)
        ));
        assert_eq!(fixture.submit_calls.get(), 0);
    }
    let unknown = Fixture {
        estimate_unavailable: true,
        ..Fixture::default()
    };
    assert!(matches!(
        Host::new(&store, &unknown, POLICY).prepare(id, request()),
        Err(Error::Provider(ProviderError::EstimateUnavailable)),
    ));

    let host = Host::new(&store, &provider, POLICY);
    let review = host.prepare(id, request()).unwrap();
    assert!(host.prepare(id, request()).unwrap() == review);
    assert_eq!(provider.estimate_calls.get(), 1);
    assert!(matches!(host.advance(id), Err(Error::ConsentRequired)));
    let mut modified = review.clone();
    modified.estimate.max_credits -= 1;
    assert!(matches!(
        host.approve(&modified),
        Err(Error::ReviewMismatch)
    ));
    modified.request.prompt.push('!');
    assert!(matches!(
        host.prepare(id, modified.request),
        Err(Error::IdConflict)
    ));
    host.approve(&review).unwrap();
    assert!(matches!(offline.advance(id), Err(Error::ExternalDisabled)));
    let cheaper = Host::new(
        &store,
        &provider,
        Policy {
            max_credits: 7,
            ..POLICY
        },
    );
    assert!(matches!(cheaper.advance(id), Err(Error::OutsideBudget)));
    let other = Fixture {
        binding: Some("different_account"),
        ..Fixture::default()
    };
    assert!(matches!(
        Host::new(&store, &other, POLICY).advance(id),
        Err(Error::ProviderMismatch)
    ));
    assert_eq!(store.status(id).unwrap(), Status::Ready);
    assert_eq!(provider.submit_calls.get(), 0);
}

#[test]
fn expired_approval_cannot_submit_even_when_local() {
    let paths = Paths::new();
    let store = paths.open();
    let id = JobId::new_v4();
    let provider = Fixture {
        local: true,
        ..Fixture::default()
    };
    let host = Host::new(
        &store,
        &provider,
        Policy {
            allow_external: false,
            ..POLICY
        },
    );
    ready(&host, id);
    let mut record = store.0.read(id).unwrap();
    record.review.expires_at_unix_secs = 0;
    store.0.save(&record).unwrap();
    assert!(matches!(host.advance(id), Err(Error::QuoteExpired)));
    assert_eq!(provider.submit_calls.get(), 0);
    assert_eq!(host.cancel(id).unwrap(), Status::Cancelled);
    assert_eq!(host.advance(id).unwrap(), Status::Cancelled);
    assert_eq!(provider.cancel_calls.get(), 0);
}

#[test]
fn ambiguous_submission_recovers_after_restart_without_duplicate() {
    let paths = Paths::new();
    let id = JobId::new_v4();
    let provider = Fixture {
        lost_submission: true,
        ..Fixture::default()
    };
    {
        let store = paths.open();
        let host = Host::new(&store, &provider, POLICY);
        ready(&host, id);
        assert!(matches!(
            host.advance(id),
            Err(Error::Provider(ProviderError::Unavailable))
        ));
    }
    let store = paths.open();
    assert_eq!(store.status(id).unwrap(), Status::SubmissionUncertain);
    let host = Host::new(&store, &provider, POLICY);
    assert_eq!(host.advance(id).unwrap(), Status::SubmissionUncertain);
    assert_eq!(host.advance(id).unwrap(), Status::Running);
    let result = host.advance(id).unwrap();
    assert!(matches!(&result, Status::Unapproved { artifact } if artifact.bytes == 1500));
    assert_eq!(host.advance(id).unwrap(), result);
    assert_eq!(paths.open().status(id).unwrap(), result);
    assert_eq!(provider.submit_calls.get(), 1);
    assert_eq!(provider.recover_calls.get(), 2);
    assert_ne!(provider.last_key.get(), Some(id));
    assert_eq!(fs::read_dir(paths.project.path()).unwrap().count(), 0);
}

#[test]
fn cancellation_recovers_unknown_id_and_retries_lost_acknowledgement() {
    let paths = Paths::new();
    let provider = Fixture {
        lost_submission: true,
        lost_cancel: Cell::new(true),
        cancel_pending: Cell::new(true),
        ..Fixture::default()
    };
    let id = JobId::new_v4();
    {
        let store = paths.open();
        let host = Host::new(&store, &provider, POLICY);
        ready(&host, id);
        assert!(host.advance(id).is_err());
        assert_eq!(host.cancel(id).unwrap(), Status::Cancelling);
        assert_eq!(host.cancel(id).unwrap(), Status::Cancelling);
        assert_eq!(provider.cancel_calls.get(), 0);
        assert!(host.advance(id).is_err());
    }
    let store = paths.open();
    let host = Host::new(&store, &provider, POLICY);
    assert_eq!(store.status(id).unwrap(), Status::Cancelling);
    assert_eq!(host.advance(id).unwrap(), Status::Cancelling);
    assert_eq!(host.advance(id).unwrap(), Status::Cancelled);
    assert_eq!(host.cancel(id).unwrap(), Status::Cancelled);
    assert_eq!(provider.submit_calls.get(), 1);
    assert_eq!(provider.cancel_calls.get(), 3);
}

#[test]
fn cancellation_reports_success_if_generation_finishes_first() {
    let paths = Paths::new();
    let store = paths.open();
    let provider = Fixture {
        cancel_finished_first: true,
        ..Fixture::default()
    };
    let id = JobId::new_v4();
    let host = Host::new(&store, &provider, POLICY);
    ready(&host, id);
    assert_eq!(host.advance(id).unwrap(), Status::Running);
    let result = host.cancel(id).unwrap();
    assert!(matches!(result, Status::Unapproved { .. }));
    assert_eq!(store.status(id).unwrap(), result);
}

#[test]
fn concurrent_hosts_cannot_submit_twice() {
    let paths = Paths::new();
    let store = paths.open();
    let provider = Fixture::default();
    let id = JobId::new_v4();
    ready(&Host::new(&store, &provider, POLICY), id);

    let barrier = std::sync::Barrier::new(2);
    let advance = || {
        let store = paths.open();
        let provider = Fixture::default();
        let host = Host::new(&store, &provider, POLICY);
        barrier.wait();
        let status = host.advance(id).unwrap();
        (status, provider.submit_calls.get())
    };
    std::thread::scope(|scope| {
        let first = scope.spawn(advance);
        let second = scope.spawn(advance);
        assert_eq!(first.join().unwrap().1 + second.join().unwrap().1, 1);
    });
    assert!(matches!(
        store.status(id).unwrap(),
        Status::Unapproved { .. }
    ));
}

#[test]
fn corrupt_journal_fails_closed_instead_of_resubmitting() {
    let paths = Paths::new();
    let store = paths.open();
    let provider = Fixture::default();
    let id = JobId::new_v4();
    let host = Host::new(&store, &provider, POLICY);
    ready(&host, id);
    fs::write(paths.record(id), b"not a job").unwrap();
    assert!(matches!(host.advance(id), Err(Error::Journal(_))));
    assert!(matches!(
        host.prepare(id, request()),
        Err(Error::Journal(_))
    ));
    assert_eq!(provider.submit_calls.get(), 0);
}

#[test]
fn provider_failures_and_invalid_artifacts_are_not_imported() {
    let paths = Paths::new();
    let store = paths.open();
    for (provider, expected) in [
        (
            Fixture {
                lost_submission: true,
                definite_absence: Cell::new(true),
                ..Fixture::default()
            },
            Failure::NotAccepted,
        ),
        (
            Fixture {
                failure: Cell::new(true),
                ..Fixture::default()
            },
            Failure::GenerationFailed,
        ),
        (
            Fixture {
                expired: Cell::new(true),
                ..Fixture::default()
            },
            Failure::Expired,
        ),
        (
            Fixture {
                result_bytes: Some(2049),
                ..Fixture::default()
            },
            Failure::ResultOutsideLimits,
        ),
    ] {
        let id = JobId::new_v4();
        let host = Host::new(&store, &provider, POLICY);
        ready(&host, id);
        let _ = host.advance(id);
        let failed = Status::Failed { reason: expected };
        assert_eq!(host.advance(id).unwrap(), failed);
        assert_eq!(host.cancel(id).unwrap(), failed);
        assert_eq!(provider.submit_calls.get(), 1);
        assert_eq!(provider.cancel_calls.get(), 0);
    }

    let provider = Fixture {
        wrong_job: Cell::new(true),
        ..Fixture::default()
    };
    let id = JobId::new_v4();
    let host = Host::new(&store, &provider, POLICY);
    ready(&host, id);
    host.advance(id).unwrap();
    assert!(matches!(
        host.advance(id),
        Err(Error::Provider(ProviderError::Protocol))
    ));
    assert_eq!(store.status(id).unwrap(), Status::Running);
    assert!(Token::new("https://example.com/file").is_err());
    assert!(Token::new("../secret").is_err());
    assert!(serde_json::from_str::<Token>("\"../secret\"").is_err());
}

#[test]
fn journal_is_project_scoped_and_cannot_write_into_the_checkout() {
    let paths = Paths::new();
    let root = paths.project.path();
    assert!(JobStore::open(root, root).is_err());
    let nested = root.join("nested");
    fs::create_dir(&nested).unwrap();
    assert!(JobStore::open(root, &nested).is_err());
    let store = paths.open();
    let provider = Fixture::default();
    let id = JobId::new_v4();
    ready(&Host::new(&store, &provider, POLICY), id);
    let other = tempfile::tempdir().unwrap();
    let other_store = JobStore::open(other.path(), paths.state.path()).unwrap();
    assert!(matches!(other_store.status(id), Err(Error::Missing)));
    let record = paths.record(id);
    assert!(!serde_json::to_string(&store.status(id).unwrap())
        .unwrap()
        .contains("lichen"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        assert_eq!(
            fs::metadata(record.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&record).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let link = paths.state.path().join("checkout");
        symlink(root, &link).unwrap();
        assert!(JobStore::open(root, &link).is_err());
    }
}
