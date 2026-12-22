//! HTTP surface for the `arcana-cosmos` community slice: the discoverability
//! layer over published releases.
//!
//! Routes (mounted under `/community`):
//!
//! - `POST /community/listings` — list a release for discovery.
//! - `GET /community/listings` — the catalog.
//! - `GET /community/listings/{id}` — one release.
//! - `POST /community/discover` — compatible, non-revoked releases, optionally
//!   narrowed by tags (an empty tag filter matches all).
//! - `POST /community/listings/{id}/revoke` — moderate a release out of the
//!   catalog (it leaves discovery and refuses new installs; existing installs
//!   keep launching).
//! - `POST /community/install` — install a release for a player.
//! - `POST /community/launch` — launch an existing install.
//!
//! The index lives behind an [`Arc<RwLock<CommunityIndex>>`]; handlers return
//! `(StatusCode, Json<Value>)` in the same shape as the rest of the server.

use crate::AppState;
use std::sync::{Arc, RwLock};

use arcana_cosmos::community::IndexError;
use arcana_cosmos::publish_play::PlayerProfile;
use arcana_cosmos::{CommunityIndex, CommunityRelease, Install, Revocation};
use axum::extract::Path;
use axum::extract::State as AxumState;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

type ApiResult = (StatusCode, Json<serde_json::Value>);

/// The community service state: an [`Arc<RwLock<CommunityIndex>>`].
#[derive(Clone)]
pub struct CommunityService {
    index: Arc<RwLock<CommunityIndex>>,
}

impl CommunityService {
    pub fn new() -> Self {
        Self {
            index: Arc::new(RwLock::new(CommunityIndex::new())),
        }
    }
}

impl Default for CommunityService {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

/// Body for `POST /discover`: the player profile plus an optional tag filter.
#[derive(Deserialize)]
struct DiscoverRequest {
    player: PlayerProfile,
    #[serde(default)]
    tags: Vec<String>,
}

/// Body for `POST /install`.
#[derive(Deserialize)]
struct InstallRequest {
    id: String,
}

/// Body for `POST /launch`.
#[derive(Deserialize)]
struct LaunchRequest {
    install_id: u64,
}

/// Body for `POST /listings/{id}/revoke`.
#[derive(Deserialize)]
struct RevokeRequest {
    reason: String,
}

// ---------------------------------------------------------------------------
// JSON helpers
// ---------------------------------------------------------------------------

fn release_json(release: &CommunityRelease) -> serde_json::Value {
    serde_json::to_value(release).expect("CommunityRelease serializes")
}

fn install_json(install: &Install) -> serde_json::Value {
    serde_json::to_value(install).expect("Install serializes")
}

fn revocation_json(revocation: &Revocation) -> serde_json::Value {
    serde_json::to_value(revocation).expect("Revocation serializes")
}

fn error_status(err: IndexError) -> ApiResult {
    match err {
        IndexError::DuplicateListing(id) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "duplicate listing", "id": id })),
        ),
        IndexError::UnknownListing(id) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown listing", "id": id })),
        ),
        IndexError::AlreadyRevoked(id) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "already revoked", "id": id })),
        ),
        IndexError::Revoked(id, reason) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "revoked", "id": id, "reason": reason })),
        ),
        IndexError::UnknownInstall(n) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown install", "install_id": n })),
        ),
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `POST /community/listings` — list a release for discovery.
async fn list_release(
    AxumState(state): AxumState<CommunityService>,
    Json(release): Json<CommunityRelease>,
) -> ApiResult {
    let mut index = state.index.write().expect("community lock");
    match index.list(release.clone()) {
        Ok(()) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "release": release_json(&release) })),
        ),
        Err(err) => error_status(err),
    }
}

/// `GET /community/listings` — the catalog.
async fn list_all(AxumState(state): AxumState<CommunityService>) -> ApiResult {
    let index = state.index.read().expect("community lock");
    let releases: Vec<serde_json::Value> = index.listings().into_iter().map(release_json).collect();
    (
        StatusCode::OK,
        Json(serde_json::json!({ "listings": releases })),
    )
}

/// `GET /community/listings/{id}` — one release.
async fn fetch_listing(
    AxumState(state): AxumState<CommunityService>,
    Path(id): Path<String>,
) -> ApiResult {
    let index = state.index.read().expect("community lock");
    match index.release(&id) {
        Some(release) => (
            StatusCode::OK,
            Json(serde_json::json!({ "release": release_json(release) })),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown listing", "id": id })),
        ),
    }
}

/// `POST /community/discover` — compatible, non-revoked releases.
async fn discover(
    AxumState(state): AxumState<CommunityService>,
    Json(body): Json<DiscoverRequest>,
) -> ApiResult {
    let index = state.index.read().expect("community lock");
    let tags: Vec<&str> = body.tags.iter().map(String::as_str).collect();
    let matches = index.discover(&body.player, &tags);
    (
        StatusCode::OK,
        Json(serde_json::json!({ "matches": matches })),
    )
}

/// `POST /community/install` — install a release.
async fn install_release(
    AxumState(state): AxumState<CommunityService>,
    Json(body): Json<InstallRequest>,
) -> ApiResult {
    let mut index = state.index.write().expect("community lock");
    match index.install(&body.id) {
        Ok(install) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "install": install_json(&install) })),
        ),
        Err(err) => error_status(err),
    }
}

/// `POST /community/launch` — launch an existing install.
async fn launch_install(
    AxumState(state): AxumState<CommunityService>,
    Json(body): Json<LaunchRequest>,
) -> ApiResult {
    let index = state.index.read().expect("community lock");
    match index.launch(body.install_id) {
        Ok(manifest) => (
            StatusCode::OK,
            Json(
                serde_json::json!({ "manifest": serde_json::to_value(manifest).expect("manifest serializes") }),
            ),
        ),
        Err(err) => error_status(err),
    }
}

/// `POST /community/listings/{id}/revoke` — moderate a release out.
async fn revoke_listing(
    AxumState(state): AxumState<CommunityService>,
    Path(id): Path<String>,
    Json(body): Json<RevokeRequest>,
) -> ApiResult {
    let mut index = state.index.write().expect("community lock");
    match index.revoke(&id, &body.reason) {
        Ok(revocation) => (
            StatusCode::OK,
            Json(serde_json::json!({ "revocation": revocation_json(&revocation) })),
        ),
        Err(err) => error_status(err),
    }
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

/// The community routes (prefix-less, state not yet provided).
///
/// Returns `Router<CommunityService>`; [`community_router`] provides the
/// service via [`axum::Router::with_state`], which re-types the router to
/// `Router<AppState>` so [`crate::app_with_state`] can nest it under
/// `/community`.
fn community_routes() -> Router<CommunityService> {
    Router::new()
        .route("/listings", post(list_release).get(list_all))
        .route("/listings/{id}", get(fetch_listing))
        .route("/listings/{id}/revoke", post(revoke_listing))
        .route("/discover", post(discover))
        .route("/install", post(install_release))
        .route("/launch", post(launch_install))
}

/// Build the community router, mounted under `/community`.
///
/// Mirrors [`crate::cosmos_marketplace::marketplace_router`]: the
/// [`CommunityService`] is constructed internally and provided via
/// [`axum::Router::with_state`], which re-types the router to `Router<AppState>`
/// so [`crate::app_with_state`] can nest it. The `_state` argument is unused;
/// it exists for signature parity.
pub fn community_router(_state: AppState) -> Router<AppState> {
    community_routes().with_state(CommunityService::new())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_package::{GuestProfile, ReleaseManifest};
    use arcana_project::Version;

    fn version(major: u32, minor: u32, patch: u32) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    /// A listed release: `id`, the engine it requires, the guest profile it
    /// hosts, and its tags.
    fn release(
        id: &str,
        engine: (u32, u32, u32),
        guest: GuestProfile,
        tags: Vec<&str>,
    ) -> CommunityRelease {
        CommunityRelease {
            id: id.into(),
            release: ReleaseManifest {
                name: id.into(),
                version: version(0, 1, 0),
                engine: version(engine.0, engine.1, engine.2),
                format_version: version(0, 1, 0),
                entry_scene: "scenes/main.scene.json".into(),
                guest_profile: guest,
                project_files: vec![],
                assets: vec![],
            },
            tags: tags.into_iter().map(Into::into).collect(),
        }
    }

    /// A player profile: the engine it runs, the format it supports, and the
    /// guest profile it hosts.
    fn player(engine: (u32, u32, u32), guest: GuestProfile) -> PlayerProfile {
        PlayerProfile {
            engine: version(engine.0, engine.1, engine.2),
            format_version: version(0, 1, 0),
            guest_profile: guest,
        }
    }

    #[test]
    fn list_then_release_returns_it() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        index
            .list(release(
                "kart-racer",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect("list");
        assert!(index.release("kart-racer").is_some());
        assert_eq!(index.listings().len(), 1);
    }

    #[test]
    fn duplicate_listing_is_conflict() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        index
            .list(release(
                "dup",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect("first list");
        let err = index
            .list(release(
                "dup",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect_err("duplicate should be rejected");
        assert!(matches!(err, IndexError::DuplicateListing(_)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[test]
    fn discover_filters_by_compatibility_and_tags() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        // Compatible: engine major matches and player engine >= release engine.
        index
            .list(release(
                "compatible",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect("list");
        // Incompatible: engine major 2 != player major 0.
        index
            .list(release(
                "incompatible",
                (2, 0, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect("list");
        // Right engine, wrong guest profile.
        index
            .list(release(
                "wrong-guest",
                (0, 1, 0),
                GuestProfile::MeteredWasm,
                vec!["racing"],
            ))
            .expect("list");

        let p = player((0, 2, 0), GuestProfile::Native);
        let matches = index.discover(&p, &["racing"]);
        assert_eq!(matches, vec!["compatible"]);
    }

    #[test]
    fn discover_empty_tags_matches_all_compatible() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        index
            .list(release(
                "a",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect("list");
        index
            .list(release(
                "b",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["puzzle"],
            ))
            .expect("list");

        let p = player((0, 2, 0), GuestProfile::Native);
        let matches = index.discover(&p, &[]);
        assert_eq!(matches.len(), 2);
        assert!(matches.iter().any(|m| m == "a"));
        assert!(matches.iter().any(|m| m == "b"));
    }

    #[test]
    fn discover_excludes_revoked() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        index
            .list(release(
                "a",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect("list");
        index.revoke("a", "takedown").expect("revoke");

        let p = player((0, 2, 0), GuestProfile::Native);
        let matches = index.discover(&p, &["racing"]);
        assert!(matches.is_empty());
    }

    #[test]
    fn install_then_launch() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        index
            .list(release(
                "kart-racer",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect("list");
        let install = index.install("kart-racer").expect("install");
        let manifest = index.launch(install.id).expect("launch");
        assert_eq!(manifest.name, "kart-racer");
    }

    #[test]
    fn install_unknown_release_is_not_found() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        let err = index
            .install("nope")
            .expect_err("unknown release should fail");
        assert!(matches!(err, IndexError::UnknownListing(_)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn launch_unknown_install_is_not_found() {
        let service = CommunityService::new();
        let index = service.index.read().expect("community lock");
        let err = index.launch(999).expect_err("unknown install should fail");
        assert!(matches!(err, IndexError::UnknownInstall(_)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn revoke_blocks_new_installs_but_existing_keep_launching() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        index
            .list(release(
                "kart-racer",
                (0, 1, 0),
                GuestProfile::Native,
                vec!["racing"],
            ))
            .expect("list");
        let install = index.install("kart-racer").expect("install");
        index.revoke("kart-racer", "takedown").expect("revoke");

        // A new install is refused.
        let err = index
            .install("kart-racer")
            .expect_err("revoked release should refuse new installs");
        assert!(matches!(err, IndexError::Revoked(_, _)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::CONFLICT);

        // The existing install still launches.
        let manifest = index.launch(install.id).expect("existing install launches");
        assert_eq!(manifest.name, "kart-racer");
    }

    #[test]
    fn double_revoke_is_conflict() {
        let service = CommunityService::new();
        let mut index = service.index.write().expect("community lock");
        index
            .list(release("a", (0, 1, 0), GuestProfile::Native, vec![]))
            .expect("list");
        index.revoke("a", "takedown").expect("first revoke");
        let err = index
            .revoke("a", "again")
            .expect_err("second revoke should fail");
        assert!(matches!(err, IndexError::AlreadyRevoked(_)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[test]
    fn index_error_variants_map_to_statuses() {
        // Guard the mapping table so a new variant can't slip through.
        let cases = [
            (
                IndexError::DuplicateListing("x".into()),
                StatusCode::CONFLICT,
            ),
            (
                IndexError::UnknownListing("x".into()),
                StatusCode::NOT_FOUND,
            ),
            (IndexError::AlreadyRevoked("x".into()), StatusCode::CONFLICT),
            (
                IndexError::Revoked("x".into(), "why".into()),
                StatusCode::CONFLICT,
            ),
            (IndexError::UnknownInstall(7), StatusCode::NOT_FOUND),
        ];
        for (err, expected) in cases {
            let (status, _) = error_status(err);
            assert_eq!(status, expected);
        }
    }

    #[test]
    fn community_types_serialize_round_trip() {
        let install = Install {
            id: 1,
            release_id: "kart-racer".into(),
        };
        let json = serde_json::to_value(&install).unwrap();
        let back: Install = serde_json::from_value(json).unwrap();
        assert_eq!(back.id, 1);
        assert_eq!(back.release_id, "kart-racer");

        let revocation = Revocation {
            reason: "takedown".into(),
        };
        let json = serde_json::to_value(&revocation).unwrap();
        let back: Revocation = serde_json::from_value(json).unwrap();
        assert_eq!(back.reason, "takedown");
    }
}
