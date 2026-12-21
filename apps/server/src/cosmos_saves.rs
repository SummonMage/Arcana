//! The cloud-saves slice of [`arcana-cosmos`] over HTTP.
//!
//! Exposes the offline-first save store ([`SaveStore`]) as axum routes:
//! sync an offline edit against the current head, resolve the conflict when
//! a stale base is detected, and read the head revision, full history or the
//! pending conflict.
//!
//! The router is built with [`saves_router`] (fresh state).

use crate::AppState;
use arcana_cosmos::cloud_saves::{Resolution, SaveError, SaveStore, SyncOutcome};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Arc, RwLock};

/// A JSON API result: a status plus a JSON body.
type ApiResult = (StatusCode, Json<Value>);

/// Shared cloud-saves service state; cheap to clone (inner `Arc`).
#[derive(Clone)]
pub struct SavesService {
    store: Arc<RwLock<SaveStore>>,
}

impl SavesService {
    /// Build fresh state: an empty save store.
    pub fn new() -> Self {
        Self {
            store: Arc::new(RwLock::new(SaveStore::new())),
        }
    }
}

impl Default for SavesService {
    fn default() -> Self {
        Self::new()
    }
}

/// Build the cloud-saves router with fresh state.
pub fn saves_router(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/saves/sync", post(sync_save))
        .route("/saves/resolve", post(resolve_conflict))
        .route("/saves/head", get(get_head))
        .route("/saves/history", get(get_history))
        .route("/saves/conflict", get(get_conflict))
        .with_state(SavesService::new())
}

/// A JSON API result helper: an error body.
fn error(status: StatusCode, message: impl Into<String>) -> ApiResult {
    (status, Json(json!({ "error": message.into() })))
}

/// A JSON API result helper: a 200 JSON body.
fn ok_json(value: Value) -> ApiResult {
    (StatusCode::OK, Json(value))
}

fn json_response<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).expect("save value serializes to JSON")
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

/// Body of `POST /saves/sync`.
///
/// `base_revision` is the head the client last saw (0 for a fresh client),
/// `data` is the offline payload and `origin` names the device.
#[derive(Deserialize)]
struct SyncRequest {
    base_revision: u64,
    data: Value,
    origin: String,
}

/// The resolution body of `POST /saves/resolve`.
///
/// Either `"local"` / `"remote"` or an object carrying `"data"` with the
/// merged payload.
#[derive(Deserialize)]
#[serde(untagged)]
enum ResolutionRequest {
    Side(String),
    Data { data: Value },
}

/// Map a save error onto its HTTP status.
fn save_error_status(err: &SaveError) -> StatusCode {
    match err {
        SaveError::UnknownBase(_) => StatusCode::UNPROCESSABLE_ENTITY,
        SaveError::NoConflict => StatusCode::CONFLICT,
    }
}

/// Render a [`SyncOutcome`] as its JSON body.
fn outcome_json(outcome: SyncOutcome) -> Value {
    match outcome {
        SyncOutcome::Applied { revision } => json!({ "outcome": "applied", "revision": revision }),
        SyncOutcome::Conflict { conflict } => {
            json!({ "outcome": "conflict", "conflict": json_response(&conflict) })
        }
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `POST /saves/sync` — sync an offline edit against the current head.
async fn sync_save(State(state): State<SavesService>, Json(req): Json<SyncRequest>) -> ApiResult {
    let mut store = state.store.write().expect("save store lock poisoned");
    match store.sync_offline_edit(req.base_revision, req.data, req.origin) {
        Ok(outcome) => ok_json(outcome_json(outcome)),
        Err(err) => error(save_error_status(&err), err.to_string()),
    }
}

/// `POST /saves/resolve` — resolve the pending conflict.
async fn resolve_conflict(
    State(state): State<SavesService>,
    Json(req): Json<ResolutionRequest>,
) -> ApiResult {
    let resolution = match req {
        ResolutionRequest::Side(side) => match side.as_str() {
            "local" => Resolution::KeepLocal,
            "remote" => Resolution::KeepRemote,
            other => {
                return error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("unknown resolution '{other}'"),
                );
            }
        },
        ResolutionRequest::Data { data } => Resolution::Merge(data),
    };
    let mut store = state.store.write().expect("save store lock poisoned");
    match store.resolve(resolution) {
        Ok(revision) => ok_json(json!({ "revision": json_response(revision) })),
        Err(err) => error(save_error_status(&err), err.to_string()),
    }
}

/// `GET /saves/head` — the current head revision, or `null` when empty.
async fn get_head(State(state): State<SavesService>) -> ApiResult {
    let store = state.store.read().expect("save store lock poisoned");
    match store.head() {
        Some(revision) => ok_json(json!({ "revision": json_response(revision) })),
        None => ok_json(json!({ "revision": null })),
    }
}

/// `GET /saves/history` — the full history, oldest first.
async fn get_history(State(state): State<SavesService>) -> ApiResult {
    let store = state.store.read().expect("save store lock poisoned");
    let revisions: Vec<Value> = store.history().map(json_response).collect();
    ok_json(json!({ "revisions": revisions }))
}

/// `GET /saves/conflict` — the pending conflict, or `null` when none.
async fn get_conflict(State(state): State<SavesService>) -> ApiResult {
    let store = state.store.read().expect("save store lock poisoned");
    match store.conflict() {
        Some(conflict) => ok_json(json!({ "conflict": json_response(conflict) })),
        None => ok_json(json!({ "conflict": null })),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty store accepts a base-0 sync and applies it as revision 1.
    #[tokio::test]
    async fn empty_store_sync_applies_as_revision_one() {
        let service = SavesService::new();
        let (status, Json(body)) = sync_save(
            State(service.clone()),
            Json(SyncRequest {
                base_revision: 0,
                data: json!({ "coins": 5 }),
                origin: "device-a".to_string(),
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({ "outcome": "applied", "revision": 1 }));

        // The head is now revision 1 and no conflict is pending.
        let (_, Json(head)) = get_head(State(service.clone())).await;
        assert_eq!(head["revision"]["revision"], json!(1));
        let (_, Json(conflict)) = get_conflict(State(service.clone())).await;
        assert_eq!(conflict, json!({ "conflict": null }));
    }

    /// Syncing on top of the head fast-forwards to the next revision.
    #[tokio::test]
    async fn fast_forward_sync_applies_as_revision_two() {
        let service = SavesService::new();
        let _ = sync_save(
            State(service.clone()),
            Json(SyncRequest {
                base_revision: 0,
                data: json!({ "coins": 5 }),
                origin: "device-a".to_string(),
            }),
        )
        .await;
        let (status, Json(body)) = sync_save(
            State(service.clone()),
            Json(SyncRequest {
                base_revision: 1,
                data: json!({ "coins": 5, "level": 2 }),
                origin: "device-a".to_string(),
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({ "outcome": "applied", "revision": 2 }));

        let (_, Json(history)) = get_history(State(service.clone())).await;
        let revisions = history["revisions"].as_array().unwrap();
        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0]["revision"], json!(1));
        assert_eq!(revisions[1]["revision"], json!(2));
    }

    /// A stale base raises a recoverable conflict; resolving with the local
    /// side makes it the new head and clears the conflict.
    #[tokio::test]
    async fn stale_base_conflicts_then_resolve_local_moves_head() {
        let service = SavesService::new();
        // Device B's edit (based on revision 1) lands first and fast-forwards.
        let _ = sync_save(
            State(service.clone()),
            Json(SyncRequest {
                base_revision: 0,
                data: json!({ "coins": 5 }),
                origin: "device-a".to_string(),
            }),
        )
        .await;
        let _ = sync_save(
            State(service.clone()),
            Json(SyncRequest {
                base_revision: 1,
                data: json!({ "coins": 5, "level": 2 }),
                origin: "device-b".to_string(),
            }),
        )
        .await;

        // Device A syncs its offline edit, still based on revision 1.
        let (status, Json(body)) = sync_save(
            State(service.clone()),
            Json(SyncRequest {
                base_revision: 1,
                data: json!({ "coins": 10 }),
                origin: "device-a".to_string(),
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["outcome"], json!("conflict"));
        assert_eq!(body["conflict"]["base"]["revision"], json!(1));
        assert_eq!(body["conflict"]["remote"]["revision"], json!(2));
        assert_eq!(body["conflict"]["local"]["revision"], json!(3));

        // The conflict is pending and the head has NOT moved.
        let (_, Json(conflict)) = get_conflict(State(service.clone())).await;
        assert!(conflict["conflict"].is_object());

        // Resolving with the local side makes it the new head revision.
        let (status, Json(body)) = resolve_conflict(
            State(service.clone()),
            Json(ResolutionRequest::Side("local".to_string())),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["revision"]["revision"], json!(4));
        assert_eq!(body["revision"]["data"], json!({ "coins": 10 }));

        // Nothing was silently dropped: all four revisions are retained.
        let (_, Json(history)) = get_history(State(service.clone())).await;
        let revisions = history["revisions"].as_array().unwrap();
        assert_eq!(revisions.len(), 4);

        // The conflict is cleared.
        let (_, Json(conflict)) = get_conflict(State(service.clone())).await;
        assert_eq!(conflict, json!({ "conflict": null }));
    }

    /// Resolving without a pending conflict returns 409.
    #[tokio::test]
    async fn resolve_without_conflict_returns_409() {
        let service = SavesService::new();
        let (status, _) = resolve_conflict(
            State(service.clone()),
            Json(ResolutionRequest::Side("local".to_string())),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
}
