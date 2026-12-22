//! Arcana local server: the HTTP API.
//!
//! A self-hostable, headless server that hosts the publishing registry
//! ([`PublishingService`]) and computes competitive results from authoritative
//! server state ([`ScoringService`]) rather than trusting client-reported
//! scores (PLAN.md box 90 / box 746 / box 91).
//!
//! The router is built with [`app`] (fresh state) or [`app_with_state`] (a
//! caller-supplied [`AppState`]); [`main`](crate) binds it to a port.

pub mod cosmos_community;
pub mod cosmos_ledger;
pub mod cosmos_marketplace;
pub mod cosmos_saves;

mod scoring;

pub use arcana_publish::{
    CompatReport, PermissionKind, PermissionRecord, PublishError, PublishRequest,
    PublishingService, ReleaseRecord, Version,
};
pub use scoring::{
    Checkpoint, FinishRecord, FinishSubmission, RaceError, RacePhase, RaceResults, RaceSession,
    ScoringService, SessionState, Standing, TrackSpec,
};

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};

mod local_state;
use local_state::{CommitError, Registries, StateFile};

/// Shared local publishing and scoring state. Clones share one transaction
/// lock and (for durable state) hold the directory's exclusive writer lock.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<LocalState>,
}

struct LocalState {
    registries: RwLock<Option<Registries>>,
    file: Option<StateFile>,
}

impl AppState {
    /// Build fresh in-memory state for tests and ephemeral embedding.
    pub fn new() -> Self {
        Self::from_parts(Registries::default(), None)
    }

    /// Open local state in a dedicated, private data directory. A second
    /// process using the same directory is rejected, as are unreadable or
    /// unsupported snapshots; startup never silently discards state.
    pub fn open(directory: impl AsRef<std::path::Path>) -> io::Result<Self> {
        let (file, registries) = StateFile::open(directory.as_ref())?;
        Ok(Self::from_parts(registries, Some(file)))
    }

    fn from_parts(registries: Registries, file: Option<StateFile>) -> Self {
        Self {
            inner: Arc::new(LocalState {
                registries: RwLock::new(Some(registries)),
                file,
            }),
        }
    }

    fn read(&self, op: impl FnOnce(&Registries) -> ApiResult) -> ApiResult {
        let guard = self
            .inner
            .registries
            .read()
            .expect("registry lock poisoned");
        match guard.as_ref() {
            Some(registries) => op(registries),
            None => state_unavailable(),
        }
    }

    async fn mutate(
        self,
        op: impl FnOnce(&mut Registries) -> ApiResult + Send + 'static,
    ) -> ApiResult {
        match tokio::task::spawn_blocking(move || {
            let mut guard = self
                .inner
                .registries
                .write()
                .expect("registry lock poisoned");
            let Some(registries) = guard.as_mut() else {
                return state_unavailable();
            };
            let Some(file) = &self.inner.file else {
                return op(registries);
            };
            let mut staged = registries.snapshot();
            let response = op(&mut staged);
            if !response.0.is_success() {
                return response;
            }
            match file.commit(&staged) {
                Ok(()) => {
                    *registries = staged;
                    response
                }
                Err(CommitError::Unchanged(err)) => {
                    eprintln!("local state write failed: {err}");
                    error(StatusCode::SERVICE_UNAVAILABLE, "local state write failed")
                }
                #[cfg(unix)]
                Err(CommitError::Indeterminate(err)) => {
                    eprintln!("local state commit could not be confirmed; restart required: {err}");
                    *guard = None;
                    state_unavailable()
                }
            }
        })
        .await
        {
            Ok(response) => response,
            Err(err) => {
                eprintln!("local state task failed: {err}");
                state_unavailable()
            }
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

/// Build the router with fresh state.
pub fn app() -> Router {
    app_with_state(AppState::new())
}

/// Build the combined router for trusted in-process use.
pub fn app_with_state(state: AppState) -> Router {
    combined_router(state, false)
}

/// Build the combined network router. Serve it with
/// `into_make_service_with_connect_info::<SocketAddr>()`. The filesystem
/// publishing endpoint rejects non-loopback peers and missing peer metadata.
pub fn network_app_with_state(state: AppState) -> Router {
    combined_router(state, true)
}

/// Build only the public publishing/scoring routes, with the filesystem
/// endpoint restricted to direct loopback connections.
pub fn local_app_with_state(state: AppState) -> Router {
    local_router(true).with_state(state)
}

async fn require_loopback(request: Request, next: Next) -> Response {
    if request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|ConnectInfo(addr)| addr.ip().to_canonical().is_loopback())
    {
        next.run(request).await
    } else {
        error(
            StatusCode::FORBIDDEN,
            "filesystem publishing requires a loopback connection",
        )
        .into_response()
    }
}

fn local_router(restrict_publish: bool) -> Router<AppState> {
    let filesystem_publish = post(publish);
    let filesystem_publish = if restrict_publish {
        filesystem_publish.layer(middleware::from_fn(require_loopback))
    } else {
        filesystem_publish
    };
    Router::new()
        // Publishing registry (PLAN.md box 91).
        .route("/publish", filesystem_publish)
        .route("/releases", get(list_releases))
        .route("/releases/{version}/compat", get(compat))
        .route("/releases/{version}/rollback", post(rollback))
        .route("/releases/{version}/revoke", post(revoke))
        .route("/releases/{version}/report", get(report))
        // Authoritative scoring (PLAN.md box 746).
        .route("/races", post(create_race))
        .route("/races/{id}", get(session_state))
        .route("/races/{id}/join", post(join_race))
        .route("/races/{id}/start", post(start_race))
        .route("/races/{id}/finish", post(finish_race))
        .route("/races/{id}/results", get(results))
}

fn combined_router(state: AppState, restrict_publish: bool) -> Router {
    local_router(restrict_publish)
        // Cosmos services (PLAN.md phase 6): cloud saves, marketplace, ledger, community.
        .nest("/saves", cosmos_saves::saves_router(state.clone()))
        .nest(
            "/market",
            cosmos_marketplace::marketplace_router(state.clone()),
        )
        .nest("/ledger", cosmos_ledger::ledger_router(state.clone()))
        .nest(
            "/community",
            cosmos_community::community_router(state.clone()),
        )
        .with_state(state)
}

/// A JSON API result: a status plus a JSON body.
type ApiResult = (StatusCode, Json<Value>);

/// The default maximum number of players for a race session.
const DEFAULT_MAX_PLAYERS: usize = 4;

fn error(status: StatusCode, message: impl Into<String>) -> ApiResult {
    (status, Json(json!({ "error": message.into() })))
}

fn state_unavailable() -> ApiResult {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "local state is unavailable",
    )
}

fn ok_json(value: Value) -> ApiResult {
    (StatusCode::OK, Json(value))
}

fn json_response<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).expect("response value serializes to JSON")
}

/// Project a release record into the API's release view.
///
/// The view flattens the manifest so `version` (and the other identity
/// fields) are top-level, and adds the lifecycle fields the HTTP contract
/// uses: `active` (this release is the one new installs get), `status`
/// (`published` or `revoked`) and `revocation_reason`.
fn release_view(record: &ReleaseRecord, active: bool) -> Value {
    let manifest = &record.manifest;
    json!({
        "name": manifest.name,
        "version": json_response(&manifest.version),
        "engine": json_response(&manifest.engine),
        "format_version": json_response(&manifest.format_version),
        "entry_scene": manifest.entry_scene,
        "guest_profile": json_response(manifest.guest_profile),
        "assets": json_response(&manifest.assets),
        "permissions": json_response(&record.permissions),
        "compatible_range": json_response(&record.compatible_range),
        "counters": json_response(record.counters),
        "active": active,
        "status": if record.revoked { "revoked" } else { "published" },
        "revocation_reason": json_response(&record.revoked_reason),
    })
}

/// Whether a record is the release new installs currently get.
fn is_active(publishing: &PublishingService, record: &ReleaseRecord) -> bool {
    !record.revoked
        && publishing
            .active_version()
            .is_some_and(|key| key == record.manifest.version.to_string())
}

fn publish_error_status(err: &PublishError) -> StatusCode {
    match err {
        PublishError::VersionExists(_) | PublishError::Revoked { .. } => StatusCode::CONFLICT,
        PublishError::NotFound(_) => StatusCode::NOT_FOUND,
        PublishError::MissingPermissions(_) | PublishError::InvalidPackage(_) => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        PublishError::Package(_) => StatusCode::BAD_REQUEST,
    }
}

fn race_error_status(err: &RaceError) -> StatusCode {
    match err {
        RaceError::SessionNotFound(_) => StatusCode::NOT_FOUND,
        RaceError::AlreadyStarted | RaceError::AlreadyJoined(_) | RaceError::Full => {
            StatusCode::CONFLICT
        }
        RaceError::NotRunning
        | RaceError::InvalidSetup(_)
        | RaceError::InvalidSequence
        | RaceError::UnknownPlayer(_)
        | RaceError::MissingCheckpoints(_)
        | RaceError::TimeTooFast { .. }
        | RaceError::TimeLimitExceeded { .. }
        | RaceError::DuplicateFinish(_) => StatusCode::UNPROCESSABLE_ENTITY,
    }
}

/// Parse a `major.minor.patch` version string.
fn parse_version(text: &str) -> Option<Version> {
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Version {
        major,
        minor,
        patch,
    })
}

// ---------------------------------------------------------------------------
// Publishing routes
// ---------------------------------------------------------------------------

/// `POST /publish` — publish a release from a package directory.
async fn publish(State(state): State<AppState>, Json(req): Json<PublishRequest>) -> ApiResult {
    state
        .mutate(move |registries| {
            let publishing = &mut registries.publishing;
            match publishing.publish(req) {
                Ok(record) => {
                    let record = record.clone();
                    let active = is_active(publishing, &record);
                    (StatusCode::CREATED, Json(release_view(&record, active)))
                }
                Err(err) => error(publish_error_status(&err), err.to_string()),
            }
        })
        .await
}

/// `GET /releases` — list published versions and the active one.
///
/// `active` is the active release's version object, or `null` when nothing
/// published is active (including when the active release was revoked).
async fn list_releases(State(state): State<AppState>) -> ApiResult {
    state.read(|registries| {
        let publishing = &registries.publishing;
        let active = publishing
            .active_version()
            .and_then(|version| publishing.get(version))
            .filter(|record| !record.revoked)
            .map(|record| json_response(&record.manifest.version));
        let releases: Vec<Value> = publishing
            .list()
            .map(|record| release_view(record, is_active(publishing, record)))
            .collect();
        ok_json(json!({ "active": active, "releases": releases }))
    })
}

/// `GET /releases/:version/compat?player=<ver>` — compatibility check.
async fn compat(
    State(state): State<AppState>,
    Path(version): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    let Some(player) = query.get("player") else {
        return error(StatusCode::BAD_REQUEST, "missing 'player' query parameter");
    };
    let Some(player_version) = parse_version(player) else {
        return error(
            StatusCode::BAD_REQUEST,
            format!("invalid player version '{player}'"),
        );
    };
    let Some(release_version) = parse_version(&version) else {
        return error(
            StatusCode::BAD_REQUEST,
            format!("invalid release version '{version}'"),
        );
    };
    state.read(|registries| {
        let report = registries
            .publishing
            .check_compatibility(&release_version.to_string(), &player_version);
        ok_json(json_response(report))
    })
}

/// `POST /releases/:version/rollback` — roll back the active version.
async fn rollback(State(state): State<AppState>, Path(version): Path<String>) -> ApiResult {
    let Some(release_version) = parse_version(&version) else {
        return error(
            StatusCode::BAD_REQUEST,
            format!("invalid release version '{version}'"),
        );
    };
    state
        .mutate(move |registries| {
            let publishing = &mut registries.publishing;
            match publishing.rollback(&release_version.to_string()) {
                Ok(record) => {
                    let record = record.clone();
                    let active = is_active(publishing, &record);
                    ok_json(release_view(&record, active))
                }
                Err(err) => error(publish_error_status(&err), err.to_string()),
            }
        })
        .await
}

/// `POST /releases/:version/revoke` — revoke a release.
async fn revoke(
    State(state): State<AppState>,
    Path(version): Path<String>,
    body: Bytes,
) -> ApiResult {
    let Some(release_version) = parse_version(&version) else {
        return error(
            StatusCode::BAD_REQUEST,
            format!("invalid release version '{version}'"),
        );
    };
    let reason: Option<String> = if body.is_empty() {
        None
    } else {
        serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|value| {
                value
                    .get("reason")
                    .and_then(|reason| reason.as_str())
                    .map(str::to_string)
            })
    };
    let reason = reason.unwrap_or_else(|| "revoked".to_string());
    state
        .mutate(move |registries| {
            let publishing = &mut registries.publishing;
            match publishing.revoke(&release_version.to_string(), reason) {
                Ok(record) => {
                    let record = record.clone();
                    let active = is_active(publishing, &record);
                    ok_json(release_view(&record, active))
                }
                Err(err) => error(publish_error_status(&err), err.to_string()),
            }
        })
        .await
}

/// `GET /releases/:version/report` — usage counters for a release.
async fn report(State(state): State<AppState>, Path(version): Path<String>) -> ApiResult {
    let Some(release_version) = parse_version(&version) else {
        return error(
            StatusCode::BAD_REQUEST,
            format!("invalid release version '{version}'"),
        );
    };
    state.read(|registries| {
        let publishing = &registries.publishing;
        match publishing.report(&release_version.to_string()) {
            Ok(record) => ok_json(release_view(record, is_active(publishing, record))),
            Err(err) => error(publish_error_status(&err), err.to_string()),
        }
    })
}

// ---------------------------------------------------------------------------
// Scoring routes (authoritative, PLAN.md box 746)
// ---------------------------------------------------------------------------

/// Body for `POST /races`.
#[derive(Debug, Deserialize)]
struct CreateRaceRequest {
    /// The track definition (checkpoints and optional time limit).
    track: TrackSpec,
    /// Maximum number of players; defaults to [`DEFAULT_MAX_PLAYERS`].
    #[serde(default)]
    max_players: Option<usize>,
}

/// Body for `POST /races/:id/join`.
#[derive(Debug, Deserialize)]
struct JoinRaceRequest {
    /// The player to register.
    player: String,
}

/// `POST /races` — create a race session.
async fn create_race(
    State(state): State<AppState>,
    Json(req): Json<CreateRaceRequest>,
) -> ApiResult {
    let max_players = req.max_players.unwrap_or(DEFAULT_MAX_PLAYERS);
    state
        .mutate(
            move |registries| match registries.scoring.create(req.track, max_players) {
                Ok(id) => match registries.scoring.state(&id) {
                    Ok(session) => (StatusCode::CREATED, Json(json_response(session))),
                    Err(err) => error(race_error_status(&err), err.to_string()),
                },
                Err(err) => error(race_error_status(&err), err.to_string()),
            },
        )
        .await
}

/// `GET /races/:id` — the current session state.
async fn session_state(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    state.read(|registries| match registries.scoring.state(&id) {
        Ok(session) => ok_json(json_response(session)),
        Err(err) => error(race_error_status(&err), err.to_string()),
    })
}

/// `POST /races/:id/join` — register a player.
async fn join_race(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<JoinRaceRequest>,
) -> ApiResult {
    state
        .mutate(
            move |registries| match registries.scoring.join(&id, &req.player) {
                Ok(session) => ok_json(json_response(session)),
                Err(err) => error(race_error_status(&err), err.to_string()),
            },
        )
        .await
}

/// `POST /races/:id/start` — start the race.
async fn start_race(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    state
        .mutate(move |registries| match registries.scoring.start(&id) {
            Ok(session) => ok_json(json_response(session)),
            Err(err) => error(race_error_status(&err), err.to_string()),
        })
        .await
}

/// `POST /races/:id/finish` — submit a finish, validated against server state.
async fn finish_race(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(submission): Json<FinishSubmission>,
) -> ApiResult {
    state
        .mutate(
            move |registries| match registries.scoring.submit_finish(&id, &submission) {
                Ok(record) => ok_json(json_response(record)),
                Err(err) => error(race_error_status(&err), err.to_string()),
            },
        )
        .await
}

/// `GET /races/:id/results` — the authoritative standings.
async fn results(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    state.read(|registries| match registries.scoring.results(&id) {
        Ok(standings) => ok_json(json_response(standings)),
        Err(err) => error(race_error_status(&err), err.to_string()),
    })
}
