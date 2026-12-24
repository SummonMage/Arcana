//! Headless asset worker orchestration with no network client or asset importer.
//!
//! Enable providers explicitly in trusted host code. An RPC layer may expose
//! preparation, local status, and cancellation, but not approval, policy
//! construction, or the journal. Show the exact [`Review`] to the user; call
//! [`Host::approve`] only after affirmative human consent. Library types do not
//! isolate untrusted code executing inside the same process.
//!
//! Provider results are unapproved references. Download, inspection, validation,
//! licensing, and approval for project use are separate.

mod journal;
#[cfg(test)]
mod tests;

use std::{
    io,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;
pub use uuid::Uuid as JobId;

pub const MAX_PROMPT_BYTES: usize = 4_000;
pub const MAX_RESULT_BYTES: u64 = 100 * 1024 * 1024;
const QUOTE_TTL: u64 = 15 * 60;

/// Opaque provider/account, remote job, or artifact reference. This is not a
/// URL, credential, provider payload, or path to open.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String")]
pub struct Token(String);

impl Token {
    pub fn new(value: impl Into<String>) -> Result<Self, Error> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 128
            || !value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err(Error::InvalidToken);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Token {
    type Error = Error;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Model,
    Image,
    Material,
}

/// This is the only job payload given to the provider, besides the approved
/// limits and an idempotency key. Show all prompt text before asking for consent.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub kind: AssetKind,
    pub prompt: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Execution {
    Local,
    External,
}

/// Non-secret account/configuration binding. A change to destination, account,
/// model or billing terms requires a different binding unless the new
/// configuration honors the same quotes and keys.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProviderIdentity {
    pub binding: Token,
    pub execution: Execution,
}

/// Per-job ceilings configured by the trusted host, not a balance check or
/// aggregate spending cap. Credits are the named provider's billing unit.
#[derive(Clone, Copy)]
pub struct Policy {
    pub allow_external: bool,
    pub max_credits: u32,
    pub max_result_bytes: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Estimate {
    pub max_credits: u32,
    pub max_result_bytes: u64,
}

/// Snapshot presented to the user. Expiry applies only to first submission;
/// recovery and cancellation of already-started work are still possible.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
pub struct Review {
    pub id: JobId,
    pub provider: ProviderIdentity,
    pub request: Request,
    pub estimate: Estimate,
    pub expires_at_unix_secs: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct UnapprovedArtifact {
    pub token: Token,
    pub kind: AssetKind,
    pub bytes: u64,
}

/// Safe summary codes; raw provider errors may contain secrets or prompts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    NotAccepted,
    GenerationFailed,
    Expired,
    ResultOutsideLimits,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    AwaitingConsent,
    Ready,
    SubmissionUncertain,
    Running,
    Cancelling,
    Unapproved { artifact: UnapprovedArtifact },
    Failed { reason: Failure },
    Cancelled,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Recovery {
    Found(Token),
    /// The key was not accepted and can no longer be accepted. A timeout,
    /// stale 404 or uncertainty about retention must not be mapped here.
    NotAccepted,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteState {
    Running,
    Succeeded(UnapprovedArtifact),
    Failed,
    Expired,
    Cancelled,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Observation {
    pub job: Token,
    pub state: RemoteState,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum ProviderError {
    #[error("no enforceable estimate is available")]
    EstimateUnavailable,
    #[error("provider unavailable; outcome may be unknown")]
    Unavailable,
    #[error("invalid provider response")]
    Protocol,
}

/// Trusted adapter callbacks. Use bounded timeouts, never wait for generation
/// completion, and never re-enter the job store from these callbacks.
pub trait Provider {
    fn identity(&self) -> ProviderIdentity;

    /// Local and non-billable; must not contact the provider or share the
    /// request. Return an error if the ceiling cannot be enforced.
    fn estimate(&self, request: &Request) -> Result<Estimate, ProviderError>;

    /// Atomically enforce the approved limits or reject without charging.
    /// A provider key must always refer to the original intent and account.
    fn submit(
        &self,
        key: JobId,
        request: &Request,
        approved: Estimate,
    ) -> Result<Token, ProviderError>;

    /// Look up a possibly accepted submission without creating one.
    fn recover(&self, key: JobId) -> Result<Recovery, ProviderError>;
    fn poll(&self, job: &Token) -> Result<Observation, ProviderError>;

    /// Idempotently request cancellation. Return `Running` until terminal
    /// confirmation, or report the actual outcome if completion won the race.
    fn cancel(&self, job: &Token) -> Result<Observation, ProviderError>;
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid asset worker token")]
    InvalidToken,
    #[error("prompt must be nonempty and at most {MAX_PROMPT_BYTES} bytes")]
    InvalidPrompt,
    #[error("job id not found")]
    Missing,
    #[error("job key already names a different request")]
    IdConflict,
    #[error("external asset workers are not enabled")]
    ExternalDisabled,
    #[error("estimate exceeds host limits or has no valid output bound")]
    OutsideBudget,
    #[error("the review has expired; create a new intent for a new estimate")]
    QuoteExpired,
    #[error("human approval is required")]
    ConsentRequired,
    #[error("the reviewed terms did not match a job awaiting consent")]
    ReviewMismatch,
    #[error("the job is bound to a different provider configuration")]
    ProviderMismatch,
    #[error("job journal cannot be used: {0}")]
    Journal(#[from] io::Error),
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

/// Local status does not require an adapter, prompt, or account.
pub struct JobStore(journal::Journal);

impl JobStore {
    /// Open project-scoped state in an existing, trusted, private per-user
    /// directory outside the checkout. Never back up or export this as project data.
    pub fn open(
        project_root: impl AsRef<Path>,
        state_root: impl AsRef<Path>,
    ) -> Result<Self, Error> {
        Ok(Self(journal::Journal::open(
            project_root.as_ref(),
            state_root.as_ref(),
        )?))
    }

    pub fn status(&self, id: JobId) -> Result<Status, Error> {
        let _lock = self.0.lock()?;
        Ok(self.0.read(id)?.state.status())
    }
}

/// An explicit execution capability held by the host, not a tool client.
/// Methods execute at most one adapter operation (besides checking identity).
pub struct Host<'a> {
    store: &'a JobStore,
    provider: &'a dyn Provider,
    policy: Policy,
}

impl<'a> Host<'a> {
    pub fn new(store: &'a JobStore, provider: &'a dyn Provider, policy: Policy) -> Self {
        Self {
            store,
            provider,
            policy,
        }
    }

    /// Prepare a durable review without external work. Reuse the same UUID
    /// across retries of one intent. This ID is scoped to the project.
    pub fn prepare(&self, id: JobId, request: Request) -> Result<Review, Error> {
        let provider = self.provider.identity();
        self.check_enabled(&provider)?;
        request.validate()?;
        let _lock = self.store.0.lock()?;
        match self.store.0.read(id) {
            Ok(job) => {
                if job.review.request != request || job.review.provider != provider {
                    return Err(Error::IdConflict);
                }
                self.check_budget(job.review.estimate)?;
                return Ok(job.review);
            }
            Err(Error::Missing) => {}
            Err(error) => return Err(error),
        }
        let estimate = self.provider.estimate(&request)?;
        self.check_budget(estimate)?;
        let review = Review {
            id,
            provider,
            request,
            estimate,
            expires_at_unix_secs: now()?.saturating_add(QUOTE_TTL),
        };
        self.store.0.save(&Record {
            review: review.clone(),
            provider_key: JobId::new_v4(),
            state: State::AwaitingConsent,
        })?;
        Ok(review)
    }

    /// Trusted human approval path, bound to the exact unchanged review.
    pub fn approve(&self, shown: &Review) -> Result<(), Error> {
        let _lock = self.store.0.lock()?;
        let mut job = self.store.0.read(shown.id)?;
        if job.review != *shown || !matches!(job.state, State::AwaitingConsent | State::Ready) {
            return Err(Error::ReviewMismatch);
        }
        self.authorize(&job.review)?;
        job.state = State::Ready;
        self.store.0.save(&job)?;
        Ok(())
    }

    /// Submit, recover, poll, or continue cancellation. Restarting never
    /// resends a submission, including a crash before the first send.
    pub fn advance(&self, id: JobId) -> Result<Status, Error> {
        let _lock = self.store.0.lock()?;
        let mut job = self.store.0.read(id)?;
        match &job.state {
            State::AwaitingConsent => return Err(Error::ConsentRequired),
            State::Ready => {
                self.authorize(&job.review)?;
                job.state = State::Submitting;
                self.store.0.save(&job)?;
                let remote = self.provider.submit(
                    job.provider_key,
                    &job.review.request,
                    job.review.estimate,
                )?;
                job.state = State::Running { remote };
            }
            State::Submitting => {
                self.match_provider(&job.review)?;
                job.state = match self.provider.recover(job.provider_key)? {
                    Recovery::Found(remote) => State::Running { remote },
                    Recovery::NotAccepted => State::Failed {
                        reason: Failure::NotAccepted,
                    },
                    Recovery::Unknown => return Ok(Status::SubmissionUncertain),
                };
            }
            State::Running { remote } => {
                self.match_provider(&job.review)?;
                job.state = self.observe(&job, remote, self.provider.poll(remote)?)?;
                if matches!(job.state, State::Running { .. }) {
                    return Ok(Status::Running);
                }
            }
            State::Cancelling { .. } => return self.continue_cancellation(job),
            _ => return Ok(job.state.status()),
        }
        self.store.0.save(&job)?;
        Ok(job.state.status())
    }

    /// Cancel a local intent immediately. Once it may have left the host,
    /// persist cancellation before contacting the provider. No resubmission.
    pub fn cancel(&self, id: JobId) -> Result<Status, Error> {
        let _lock = self.store.0.lock()?;
        let mut job = self.store.0.read(id)?;
        match job.state {
            State::AwaitingConsent | State::Ready => {
                job.state = State::Cancelled;
                self.store.0.save(&job)?;
                return Ok(Status::Cancelled);
            }
            State::Submitting | State::Running { .. } => {
                self.match_provider(&job.review)?;
                let remote = match job.state {
                    State::Running { remote } => Some(remote),
                    _ => None,
                };
                job.state = State::Cancelling { remote };
                self.store.0.save(&job)?;
            }
            State::Cancelling { .. } => {}
            _ => return Ok(job.state.status()),
        }
        self.continue_cancellation(job)
    }

    fn continue_cancellation(&self, mut job: Record) -> Result<Status, Error> {
        self.match_provider(&job.review)?;
        let State::Cancelling { remote } = &job.state else {
            unreachable!("only called while cancelling");
        };
        job.state = if let Some(remote) = remote {
            let state = self.observe(&job, remote, self.provider.cancel(remote)?)?;
            if matches!(state, State::Cancelling { .. }) {
                return Ok(Status::Cancelling);
            }
            state
        } else {
            match self.provider.recover(job.provider_key)? {
                Recovery::Found(remote) => State::Cancelling {
                    remote: Some(remote),
                },
                Recovery::NotAccepted => State::Cancelled,
                Recovery::Unknown => return Ok(Status::Cancelling),
            }
        };
        self.store.0.save(&job)?;
        Ok(job.state.status())
    }

    fn observe(
        &self,
        job: &Record,
        remote: &Token,
        observation: Observation,
    ) -> Result<State, Error> {
        if observation.job != *remote {
            return Err(ProviderError::Protocol.into());
        }
        Ok(match observation.state {
            RemoteState::Running => job.state.clone(),
            RemoteState::Failed => State::Failed {
                reason: Failure::GenerationFailed,
            },
            RemoteState::Expired => State::Failed {
                reason: Failure::Expired,
            },
            RemoteState::Cancelled => State::Cancelled,
            RemoteState::Succeeded(artifact)
                if artifact.kind == job.review.request.kind
                    && artifact.bytes > 0
                    && artifact.bytes <= job.review.estimate.max_result_bytes =>
            {
                State::Unapproved { artifact }
            }
            RemoteState::Succeeded(_) => State::Failed {
                reason: Failure::ResultOutsideLimits,
            },
        })
    }

    fn check_enabled(&self, provider: &ProviderIdentity) -> Result<(), Error> {
        if provider.execution == Execution::External && !self.policy.allow_external {
            return Err(Error::ExternalDisabled);
        }
        Ok(())
    }

    fn match_provider(&self, review: &Review) -> Result<(), Error> {
        if self.provider.identity() != review.provider {
            return Err(Error::ProviderMismatch);
        }
        self.check_enabled(&review.provider)
    }

    fn check_budget(&self, estimate: Estimate) -> Result<(), Error> {
        if estimate.max_credits > self.policy.max_credits
            || estimate.max_result_bytes == 0
            || estimate.max_result_bytes > self.policy.max_result_bytes.min(MAX_RESULT_BYTES)
        {
            return Err(Error::OutsideBudget);
        }
        Ok(())
    }

    fn authorize(&self, review: &Review) -> Result<(), Error> {
        self.match_provider(review)?;
        self.check_budget(review.estimate)?;
        if now()? >= review.expires_at_unix_secs {
            return Err(Error::QuoteExpired);
        }
        Ok(())
    }
}

impl Request {
    fn validate(&self) -> Result<(), Error> {
        if self.prompt.len() > MAX_PROMPT_BYTES || self.prompt.trim().is_empty() {
            return Err(Error::InvalidPrompt);
        }
        Ok(())
    }
}

fn now() -> Result<u64, io::Error> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_secs())
        .map_err(io::Error::other)
}

#[derive(Deserialize, Serialize)]
struct Record {
    review: Review,
    provider_key: JobId,
    state: State,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum State {
    AwaitingConsent,
    Ready,
    Submitting,
    Running { remote: Token },
    Cancelling { remote: Option<Token> },
    Unapproved { artifact: UnapprovedArtifact },
    Failed { reason: Failure },
    Cancelled,
}

impl State {
    fn status(&self) -> Status {
        match self {
            Self::AwaitingConsent => Status::AwaitingConsent,
            Self::Ready => Status::Ready,
            Self::Submitting => Status::SubmissionUncertain,
            Self::Running { .. } => Status::Running,
            Self::Cancelling { .. } => Status::Cancelling,
            Self::Unapproved { artifact } => Status::Unapproved {
                artifact: artifact.clone(),
            },
            Self::Failed { reason } => Status::Failed { reason: *reason },
            Self::Cancelled => Status::Cancelled,
        }
    }
}
