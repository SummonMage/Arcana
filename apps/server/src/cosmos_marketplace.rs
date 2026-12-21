//! HTTP surface for the `arcana-cosmos` marketplace slice: listings,
//! purchases, and Studio imports that carry the listing's export permissions.
//!
//! Routes (mounted under `/market`):
//!
//! - `POST /market/listings` — add a catalog listing.
//! - `GET /market/listings` — the catalog.
//! - `GET /market/listings/{id}` — one listing.
//! - `POST /market/purchase` — buy a listing as a buyer.
//! - `POST /market/import` — import a purchased asset into a Studio project,
//!   honouring the listing's [`ExportPolicy`].
//!
//! The catalog lives behind an [`Arc<RwLock<Marketplace>>`]; handlers return
//! `(StatusCode, Json<Value>)` in the same shape as the rest of the server.

use crate::AppState;
use std::sync::{Arc, RwLock};

use arcana_cosmos::marketplace::{
    Entitlement, ExportPolicy, ImportRecord, Listing, MarketError, Marketplace, StudioProject,
};
use axum::extract::Path;
use axum::extract::State as AxumState;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

type ApiResult = (StatusCode, Json<serde_json::Value>);

/// The marketplace service state: an [`Arc<RwLock<Marketplace>>`].
#[derive(Clone)]
pub struct MarketplaceService {
    market: Arc<RwLock<Marketplace>>,
}

impl MarketplaceService {
    pub fn new() -> Self {
        Self {
            market: Arc::new(RwLock::new(Marketplace::new())),
        }
    }
}

impl Default for MarketplaceService {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct ListingRequest {
    id: String,
    name: String,
    license: String,
    export_policy: ExportPolicy,
    #[serde(default)]
    attribution: Option<String>,
    #[serde(default)]
    price_cents: u64,
}

#[derive(Deserialize)]
struct PurchaseRequest {
    buyer: String,
    listing_id: String,
}

#[derive(Deserialize)]
struct ImportRequest {
    entitlement_id: String,
    asset_id: String,
    project_name: String,
}

fn listing_json(listing: &Listing) -> serde_json::Value {
    serde_json::json!({
        "id": listing.id,
        "name": listing.name,
        "license": listing.license,
        "export_policy": listing.export_policy,
        "attribution": listing.attribution,
        "price_cents": listing.price_cents,
    })
}

fn entitlement_json(ent: &Entitlement) -> serde_json::Value {
    serde_json::json!({
        "id": ent.id,
        "buyer": ent.buyer,
        "listing_id": ent.listing_id,
        "license": ent.license,
    })
}

fn import_json(record: &ImportRecord) -> serde_json::Value {
    serde_json::json!({
        "asset_id": record.asset_id,
        "license": record.license,
        "export_policy": record.export_policy,
        "attribution": record.attribution,
    })
}

fn error_status(err: MarketError) -> (StatusCode, Json<serde_json::Value>) {
    match err {
        MarketError::UnknownListing(_) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown listing" })),
        ),
        MarketError::UnknownPurchase(_) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown purchase" })),
        ),
        MarketError::AlreadyOwned(_, _) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "already owned" })),
        ),
        MarketError::DuplicateListing(_) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "duplicate listing" })),
        ),
        MarketError::DuplicateAsset(_) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "duplicate asset" })),
        ),
    }
}

/// `POST /market/listings`.
async fn add_listing(
    AxumState(state): AxumState<MarketplaceService>,
    Json(body): Json<ListingRequest>,
) -> ApiResult {
    let listing = Listing {
        id: body.id,
        name: body.name,
        license: body.license,
        export_policy: body.export_policy,
        attribution: body.attribution,
        price_cents: body.price_cents,
    };
    let listing_id = listing.id.clone();
    let mut market = state.market.write().expect("market lock");
    match market.add_listing(listing) {
        Ok(()) => (
            StatusCode::CREATED,
            Json(serde_json::json!({
                "listing": listing_json(market.listing(&listing_id).expect("just added"))
            })),
        ),
        Err(err) => error_status(err),
    }
}

/// `GET /market/listings`.
async fn list_listings(AxumState(state): AxumState<MarketplaceService>) -> ApiResult {
    let market = state.market.read().expect("market lock");
    let listings: Vec<serde_json::Value> = market
        .listing_ids()
        .iter()
        .filter_map(|id| market.listing(id))
        .map(listing_json)
        .collect();
    (
        StatusCode::OK,
        Json(serde_json::json!({ "listings": listings })),
    )
}

/// `GET /market/listings/{id}`.
async fn get_listing(
    AxumState(state): AxumState<MarketplaceService>,
    Path(id): Path<String>,
) -> ApiResult {
    let market = state.market.read().expect("market lock");
    match market.listing(&id) {
        Some(listing) => (
            StatusCode::OK,
            Json(serde_json::json!({ "listing": listing_json(listing) })),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown listing" })),
        ),
    }
}

/// `POST /market/purchase`.
async fn purchase(
    AxumState(state): AxumState<MarketplaceService>,
    Json(body): Json<PurchaseRequest>,
) -> ApiResult {
    let mut market = state.market.write().expect("market lock");
    match market.purchase(&body.buyer, &body.listing_id) {
        Ok(ent) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "entitlement": entitlement_json(&ent) })),
        ),
        Err(err) => error_status(err),
    }
}

/// `POST /market/import`.
async fn import(
    AxumState(state): AxumState<MarketplaceService>,
    Json(body): Json<ImportRequest>,
) -> ApiResult {
    let market = state.market.write().expect("market lock");
    let entitlement = match market.entitlement(&body.entitlement_id) {
        Some(ent) => ent.clone(),
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "unknown purchase" })),
            )
        }
    };
    let mut project = StudioProject::new(body.project_name);
    match market.import_to_studio(&entitlement, &mut project, body.asset_id) {
        Ok(record) => {
            let record = record.clone();
            let imports: Vec<serde_json::Value> =
                project.imports().iter().map(import_json).collect();
            (
                StatusCode::CREATED,
                Json(serde_json::json!({ "import": import_json(&record), "imports": imports })),
            )
        }
        Err(err) => error_status(err),
    }
}

/// Build the marketplace router, mounted under `/market`.
pub fn marketplace_router(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/listings", post(add_listing).get(list_listings))
        .route("/listings/{id}", get(get_listing))
        .route("/purchase", post(purchase))
        .route("/import", post(import))
        .with_state(MarketplaceService::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_cosmos::marketplace::ExportError;

    fn listing(id: &str, policy: ExportPolicy) -> Listing {
        Listing {
            id: id.into(),
            name: format!("Listing {id}"),
            license: "arcana-store-eula".into(),
            export_policy: policy,
            attribution: None,
            price_cents: 500,
        }
    }

    #[tokio::test]
    async fn add_then_list_returns_the_listing() {
        let service = MarketplaceService::new();
        let mut market = service.market.write().expect("market lock");
        market
            .add_listing(listing("L1", ExportPolicy::Unrestricted))
            .expect("add");
        assert!(market.listing("L1").is_some());
        assert_eq!(market.listing_ids().len(), 1);
    }

    #[tokio::test]
    async fn purchase_unknown_listing_returns_404() {
        let service = MarketplaceService::new();
        let mut market = service.market.write().expect("market lock");
        let err = market
            .purchase("buyer", "no-such-listing")
            .expect_err("unknown listing should be rejected");
        assert!(matches!(err, MarketError::UnknownListing(_)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn purchase_already_owned_returns_409() {
        let service = MarketplaceService::new();
        let mut market = service.market.write().expect("market lock");
        market
            .add_listing(listing("L1", ExportPolicy::Unrestricted))
            .expect("add");
        market.purchase("buyer", "L1").expect("first purchase");
        let err = market
            .purchase("buyer", "L1")
            .expect_err("second purchase should be rejected");
        assert!(matches!(err, MarketError::AlreadyOwned(_, _)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn restricted_listing_export_is_rejected() {
        let service = MarketplaceService::new();
        let mut market = service.market.write().expect("market lock");
        market
            .add_listing(listing("L1", ExportPolicy::Restricted))
            .expect("add");
        let ent = market.purchase("buyer", "L1").expect("purchase");
        let mut project = StudioProject::new("proj");
        market
            .import_to_studio(&ent, &mut project, "asset-1")
            .expect("import");
        // The project now carries a restricted asset; export rejects it.
        let err = project.export().expect_err("restricted export should fail");
        assert!(matches!(err, ExportError::Restricted { .. }));
    }
}
