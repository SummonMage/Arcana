//! HTTP surface for the `arcana-cosmos` monetization slice: the sales ledger
//! (checkout → capture → settle → refund) with double-entry bookkeeping.
//!
//! Routes (mounted under `/ledger`):
//!
//! - `POST /ledger/checkout` — `{ "id", "gross_cents", "fee_bps" }` → split.
//! - `POST /ledger/capture` — `{ "id" }` → split.
//! - `POST /ledger/settle` — `{ "id" }` → split.
//! - `POST /ledger/refund` — `{ "id" }` → split.
//! - `GET /ledger/balance` — the reconciled buyer balance.
//! - `GET /ledger/{id}/state` — the transaction's lifecycle state.
//!
//! Every transaction is driven through [`arcana_cosmos::monetization::Ledger`]
//! behind an [`Arc<RwLock<_>>`]; handlers return `(StatusCode, Json<Value>)`
//! in the same shape as the rest of the server.

use crate::AppState;
use std::sync::{Arc, RwLock};

use arcana_cosmos::monetization::{Ledger, LedgerError, Split, State};
use axum::extract::Path;
use axum::extract::State as AxumState;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

type ApiResult = (StatusCode, Json<serde_json::Value>);

/// The ledger service state: an [`Arc<RwLock<Ledger>>`].
#[derive(Clone)]
pub struct LedgerService {
    ledger: Arc<RwLock<Ledger>>,
}

impl LedgerService {
    pub fn new() -> Self {
        Self {
            ledger: Arc::new(RwLock::new(Ledger::new())),
        }
    }
}

impl Default for LedgerService {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct CheckoutRequest {
    id: String,
    gross_cents: u64,
    fee_bps: u32,
}

#[derive(Deserialize)]
struct IdRequest {
    id: String,
}

fn split_json(split: &Split) -> serde_json::Value {
    serde_json::json!({
        "gross_cents": split.gross_cents,
        "platform_fee_cents": split.platform_fee_cents,
        "creator_net_cents": split.creator_net_cents,
    })
}

fn state_name(state: State) -> &'static str {
    match state {
        State::CheckedOut => "checked-out",
        State::Captured => "captured",
        State::Settled => "settled",
        State::Refunded => "refunded",
    }
}

fn error_status(err: LedgerError) -> (StatusCode, Json<serde_json::Value>) {
    match err {
        LedgerError::Unknown(_) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown transaction" })),
        ),
        LedgerError::InvalidTransition { .. } => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "invalid transition" })),
        ),
        LedgerError::FeeTooHigh(_) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "error": "fee too high" })),
        ),
        LedgerError::Duplicate(_) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "duplicate transaction" })),
        ),
    }
}

/// `POST /ledger/checkout`.
async fn checkout(
    AxumState(state): AxumState<LedgerService>,
    Json(body): Json<CheckoutRequest>,
) -> ApiResult {
    let mut ledger = state.ledger.write().expect("ledger lock");
    let id = body.id.clone();
    match ledger.checkout(id.clone(), body.gross_cents, body.fee_bps) {
        Ok(split) => (
            StatusCode::CREATED,
            Json(serde_json::json!({
                "split": split_json(&split),
                "state": ledger.state(&id).map(state_name),
            })),
        ),
        Err(err) => error_status(err),
    }
}

/// `POST /ledger/capture`.
async fn capture(
    AxumState(state): AxumState<LedgerService>,
    Json(body): Json<IdRequest>,
) -> ApiResult {
    let mut ledger = state.ledger.write().expect("ledger lock");
    match ledger.capture(&body.id) {
        Ok(split) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "split": split_json(&split),
                "state": ledger.state(&body.id).map(state_name),
            })),
        ),
        Err(err) => error_status(err),
    }
}

/// `POST /ledger/settle`.
async fn settle(
    AxumState(state): AxumState<LedgerService>,
    Json(body): Json<IdRequest>,
) -> ApiResult {
    let mut ledger = state.ledger.write().expect("ledger lock");
    match ledger.settle(&body.id) {
        Ok(split) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "split": split_json(&split),
                "state": ledger.state(&body.id).map(state_name),
            })),
        ),
        Err(err) => error_status(err),
    }
}

/// `POST /ledger/refund`.
async fn refund(
    AxumState(state): AxumState<LedgerService>,
    Json(body): Json<IdRequest>,
) -> ApiResult {
    let mut ledger = state.ledger.write().expect("ledger lock");
    match ledger.refund(&body.id) {
        Ok(split) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "split": split_json(&split),
                "state": ledger.state(&body.id).map(state_name),
            })),
        ),
        Err(err) => error_status(err),
    }
}

/// `GET /ledger/balance`.
async fn balance(AxumState(state): AxumState<LedgerService>) -> ApiResult {
    let ledger = state.ledger.read().expect("ledger lock");
    (
        StatusCode::OK,
        Json(serde_json::json!({ "balance_cents": ledger.balance() })),
    )
}

/// `GET /ledger/{id}/state`.
async fn get_state(
    AxumState(state): AxumState<LedgerService>,
    Path(id): Path<String>,
) -> ApiResult {
    let ledger = state.ledger.read().expect("ledger lock");
    match ledger.state(&id) {
        Some(st) => (
            StatusCode::OK,
            Json(serde_json::json!({ "id": id, "state": state_name(st) })),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown transaction" })),
        ),
    }
}

/// Build the ledger router, mounted under `/ledger`.
pub fn ledger_router(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/checkout", post(checkout))
        .route("/capture", post(capture))
        .route("/settle", post(settle))
        .route("/refund", post(refund))
        .route("/balance", get(balance))
        .route("/{id}/state", get(get_state))
        .with_state(LedgerService::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_cosmos::monetization::Account;

    #[tokio::test]
    async fn checkout_capture_settle_round_trip() {
        let service = LedgerService::new();
        let mut ledger = service.ledger.write().expect("ledger lock");

        let split = ledger
            .checkout("txn-1", 10_000, 500)
            .expect("checkout should succeed");
        assert_eq!(split.gross_cents, 10_000);
        assert_eq!(split.platform_fee_cents, 500); // 500 bps = 5% of 10_000
        assert_eq!(split.creator_net_cents, 9_500);

        ledger.capture("txn-1").expect("capture should succeed");
        ledger.settle("txn-1").expect("settle should succeed");

        assert_eq!(ledger.state("txn-1"), Some(State::Settled));
        // Buyer is −10_000, platform +500, creator +9_500; balance reconciles.
        assert_eq!(ledger.balance(), 0);
        assert_eq!(ledger.account_balance(Account::Platform), 500);
        assert_eq!(ledger.account_balance(Account::Creator), 9_500);
    }

    #[tokio::test]
    async fn checkout_fee_too_high_returns_422() {
        let service = LedgerService::new();
        let mut ledger = service.ledger.write().expect("ledger lock");

        let err = ledger
            .checkout("txn-2", 10_000, 10_001)
            .expect_err("fee above 100% should be rejected");
        assert!(matches!(err, LedgerError::FeeTooHigh(_)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn capture_unknown_id_returns_404() {
        let service = LedgerService::new();
        let mut ledger = service.ledger.write().expect("ledger lock");

        let err = ledger
            .capture("no-such-transaction")
            .expect_err("unknown id should be rejected");
        assert!(matches!(err, LedgerError::Unknown(_)));
        let (status, _) = error_status(err);
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
