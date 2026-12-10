use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::mempool::AdmissionError;
use crate::p2p::Node;
use crate::signatures::SignedTx;

#[derive(Deserialize)]
pub struct CreateAccount {
    pub account_id: String,
    pub initial_balance: i64,
}

fn alamat_valid(s: &str) -> bool {
    s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Router HTTP. Dipisah dari main.rs supaya bisa dipanggil tes tanpa membuka port.
pub fn router(node: Arc<Node>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/mempool", get(mempool))
        .route("/peers", get(peers_handler))
        .route("/chain", get(chain))
        .route("/state", get(state))
        .route("/invariant", get(invariant))
        .route("/accounts", post(create_account))
        .route("/accounts/:id", get(get_account))
        .route("/tx/submit", post(submit))
        .route("/tx/process", post(process))
        .with_state(node)
}

async fn health(State(node): State<Arc<Node>>) -> Json<Value> {
    Json(json!({ "node": node.node_id(), "status": "ok" }))
}

async fn mempool(State(node): State<Arc<Node>>) -> Json<Value> {
    Json(json!({
        "node": node.node_id(),
        "count": node.mempool_len(),
        "tx_ids": node.mempool_ids(),
    }))
}

async fn peers_handler(State(node): State<Arc<Node>>) -> Json<Value> {
    let mut connected = node.peer_ids();
    connected.sort();
    Json(json!({ "node": node.node_id(), "connected": connected }))
}

async fn chain(State(node): State<Arc<Node>>) -> Json<Value> {
    let c = node.chain();
    Json(json!({
        "node": node.node_id(),
        "length": c.len(),
        "blocks": c.blocks(),
        "valid": c.validate_with(node.authority()).is_ok(),
    }))
}

async fn state(State(node): State<Arc<Node>>) -> (StatusCode, Json<Value>) {
    match node.state_digest().await {
        Ok(digest) => {
            let c = node.chain();
            let tip = c.blocks().last().map(|b| b.hash.clone());
            (
                StatusCode::OK,
                Json(json!({
                    "node": node.node_id(),
                    "length": c.len(),
                    "tip": tip,
                    "digest": digest,
                })),
            )
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": e.to_string() })),
        ),
    }
}

async fn invariant(State(node): State<Arc<Node>>) -> (StatusCode, Json<Value>) {
    match node.ledger().check_invariant().await {
        Ok((saldo, minted)) => (
            StatusCode::OK,
            Json(json!({
                "total_balance": saldo,
                "total_minted": minted,
                "ok": saldo == minted,
            })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": e.to_string() })),
        ),
    }
}

async fn create_account(
    State(node): State<Arc<Node>>,
    Json(req): Json<CreateAccount>,
) -> (StatusCode, Json<Value>) {
    if !alamat_valid(&req.account_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "account_id harus alamat 40 karakter hex" })),
        );
    }
    if req.initial_balance < 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "saldo awal tidak boleh negatif" })),
        );
    }
    match node.ledger().create_account(&req.account_id, req.initial_balance).await {
        Ok(()) => (
            StatusCode::CREATED,
            Json(json!({ "account_id": req.account_id, "balance": req.initial_balance })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": e.to_string() })),
        ),
    }
}

async fn get_account(
    State(node): State<Arc<Node>>,
    Path(id): Path<String>,
) -> (StatusCode, Json<Value>) {
    match node.ledger().get_account(&id).await {
        Ok(Some(s)) => (
            StatusCode::OK,
            Json(json!({ "account_id": id, "balance": s.saldo, "nonce": s.nonce })),
        ),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "detail": format!("akun '{id}' tidak ditemukan") })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": e.to_string() })),
        ),
    }
}

async fn submit(
    State(node): State<Arc<Node>>,
    Json(tx): Json<SignedTx>,
) -> (StatusCode, Json<Value>) {
    let tx_id = tx.tx_id.clone();
    match node.submit(tx).await {
        Ok(true) => (
            StatusCode::ACCEPTED,
            Json(json!({ "tx_id": tx_id, "status": "pending" })),
        ),
        Ok(false) => (
            StatusCode::OK,
            Json(json!({ "tx_id": tx_id, "status": "already_known" })),
        ),
        Err(e @ AdmissionError::Db(_)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": e.to_string() })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": e.to_string() })),
        ),
    }
}

async fn process(State(node): State<Arc<Node>>) -> Json<Value> {
    let r = node.process().await;
    Json(json!({
        "node": node.node_id(),
        "executed": r.executed,
        "dibuang": r.dibuang,
        "ditolak": r.ditolak,
        "menunggu": r.menunggu,
    }))
}
