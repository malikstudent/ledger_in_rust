use std::env;
use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::mempool::AdmissionError;
use ledger_in_rust::p2p::Node;
use ledger_in_rust::signatures::SignedTx;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() {
    let node_id = env::var("NODE_ID").unwrap_or_else(|_| "local".into());
    let db_url = env::var("DATABASE_URL").expect("DATABASE_URL belum diset");
    let p2p_port = env::var("P2P_PORT").unwrap_or_else(|_| "6000".into());
    let http_port = env::var("HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let block_size: usize = env::var("BLOCK_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let authority = match env::var("VALIDATORS") {
        Ok(raw) if !raw.trim().is_empty() => Authority::from_env_str(&raw),
        _ => Authority::new(vec![node_id.clone()]),
    };
    let peers: Vec<String> = env::var("PEERS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&db_url)
        .await
        .expect("koneksi database gagal");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrasi gagal");

    let node = Arc::new(Node::with_config(
        &node_id,
        Ledger::new(pool),
        block_size,
        authority,
    ));

    let p2p_listener = TcpListener::bind(format!("0.0.0.0:{p2p_port}"))
        .await
        .expect("bind P2P gagal");
    node.clone().run(p2p_listener, peers).await;

    let app = Router::new()
        .route("/health", get(health))
        .route("/mempool", get(mempool))
        .route("/peers", get(peers_handler))
        .route("/chain", get(chain))
        .route("/state", get(state))
        .route("/tx/submit", post(submit))
        .route("/tx/process", post(process))
        .with_state(node);

    let http_listener = TcpListener::bind(format!("0.0.0.0:{http_port}"))
        .await
        .expect("bind HTTP gagal");
    axum::serve(http_listener, app).await.expect("server HTTP berhenti");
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
