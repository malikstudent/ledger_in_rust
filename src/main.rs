use std::env;
use std::sync::Arc;

use ledger_in_rust::api::router;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::Node;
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

    let node = Arc::new(
        Node::load(&node_id, Ledger::new(pool), block_size, authority)
            .await
            .expect("memuat state dari database gagal"),
    );

    let p2p_listener = TcpListener::bind(format!("0.0.0.0:{p2p_port}"))
        .await
        .expect("bind P2P gagal");
    node.clone().run(p2p_listener, peers).await;

    let http_listener = TcpListener::bind(format!("0.0.0.0:{http_port}"))
        .await
        .expect("bind HTTP gagal");
    axum::serve(http_listener, router(node)).await.expect("server HTTP berhenti");
}
