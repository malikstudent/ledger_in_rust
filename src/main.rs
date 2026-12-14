use std::{env, error::Error, net::SocketAddr, sync::Arc};

use ledger_in_rust::api::router_with_config;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::Node;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;

fn env_value(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_string())
}

fn socket_addr(name: &str, default: &str) -> Result<SocketAddr, Box<dyn Error>> {
    let value = env_value(name, default);
    Ok(value.parse()?)
}

fn positive_usize(name: &str, default: usize) -> Result<usize, Box<dyn Error>> {
    let value = env::var(name).map_or(Ok(default), |raw| raw.parse::<usize>())?;
    if value == 0 {
        return Err(format!("{name} harus lebih besar dari 0").into());
    }
    Ok(value)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let node_id = env_value("NODE_ID", "local");
    let db_url = env::var("DATABASE_URL").map_err(|_| "DATABASE_URL belum diset")?;
    let operator_token = env::var("OPERATOR_TOKEN")
        .map_err(|_| "OPERATOR_TOKEN harus diset sebelum node dijalankan")?;
    if operator_token.trim().is_empty() {
        return Err("OPERATOR_TOKEN tidak boleh kosong".into());
    }
    let rate_limit = positive_usize("RATE_LIMIT_PER_MINUTE", 120)?;
    let rate_limit = u32::try_from(rate_limit)?;
    let http_default = format!("0.0.0.0:{}", env_value("HTTP_PORT", "8000"));
    let p2p_default = format!("0.0.0.0:{}", env_value("P2P_PORT", "6000"));
    let http_addr = socket_addr("HTTP_ADDR", &http_default)?;
    let p2p_addr = socket_addr("P2P_ADDR", &p2p_default)?;
    let block_size = positive_usize("BLOCK_SIZE", 5)?;
    let validators = env::var("VALIDATORS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .filter(|ids| !ids.is_empty())
        .unwrap_or_else(|| vec![node_id.clone()]);
    let authority = Authority::new(validators);
    let peers = env_value("PEERS", "")
        .split(',')
        .map(str::trim)
        .filter(|addr| !addr.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();

    let db_max_connections = u32::try_from(positive_usize("DB_MAX_CONNECTIONS", 10)?)?;
    let pool = PgPoolOptions::new()
        .max_connections(db_max_connections)
        .connect(&db_url)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;

    let node = Arc::new(Node::load(&node_id, Ledger::new(pool), block_size, authority).await?);

    let p2p_listener = TcpListener::bind(p2p_addr).await?;
    node.clone().run(p2p_listener, peers).await;

    let http_listener = TcpListener::bind(http_addr).await?;
    eprintln!(
        "{}",
        serde_json::json!({"level":"info","event":"node_started","node":node_id,"http_addr":http_addr.to_string(),"p2p_addr":p2p_addr.to_string()})
    );
    let app = router_with_config(node, operator_token, rate_limit)
        .into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(http_listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("gagal memasang handler Ctrl+C");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("gagal memasang handler SIGTERM")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    eprintln!(
        "{}",
        serde_json::json!({"level":"info","event":"shutdown_signal_received"})
    );
}
