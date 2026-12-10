use std::env;
use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use ledger_in_rust::mempool::AddError;
use ledger_in_rust::tx::Tx;
use ledger_in_rust::p2p::Node;
use serde_json::{json, Value};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() {
    let node_id = env::var("NODE_ID").unwrap_or_else(|_| "local".into());
    let p2p_port = env::var("P2P_PORT").unwrap_or_else(|_| "6000".into());
    let http_port = env::var("HTTP_PORT").unwrap_or_else(|_| "8000".into());
    let peers: Vec<String> = env::var("PEERS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let node = Arc::new(Node::new(&node_id));

    // Listener P2P: 0.0.0.0 agar node bisa diakses dari jaringan Docker.
    let p2p_listener = TcpListener::bind(format!("0.0.0.0:{p2p_port}"))
        .await
        .expect("bind P2P gagal");
    node.clone().run(p2p_listener, peers).await;

    let app = Router::new()
        .route("/health", get(health))
        .route("/mempool", get(mempool))
        .route("/peers", get(peers_handler))
        .route("/tx/submit", post(submit))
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

async fn submit(
    State(node): State<Arc<Node>>,
    Json(tx): Json<Tx>,
) -> (StatusCode, Json<Value>) {
    let tx_id = tx.tx_id.clone();
    match node.submit(tx) {
        Ok(true) => (StatusCode::ACCEPTED, Json(json!({ "tx_id": tx_id, "status": "pending" }))),
        Ok(false) => (StatusCode::OK, Json(json!({ "tx_id": tx_id, "status": "already_known" }))),
        Err(AddError::TxIdTidakCocok) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "tx_id tidak cocok dengan isi transaksi" })),
        ),
    }
}
