use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::http::Request;
use axum::response::Response;
use axum::{
    extract::{ConnectInfo, DefaultBodyLimit, Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::mempool::AdmissionError;
use crate::p2p::{ConfirmError, Node};
use crate::signatures::{get_scheme, SignedTx};

const MAX_BODY_BYTES: usize = 1024 * 1024;

struct ApiState {
    node: Arc<Node>,
    operator_token: String,
    requests_per_minute: u32,
    rate_windows: Mutex<HashMap<String, (Instant, u32)>>,
}

#[derive(Deserialize)]
pub struct CreateAccount {
    pub account_id: String,
    pub initial_balance: i64,
}

#[derive(Deserialize, Serialize)]
pub struct SignedProfile {
    pub address: String,
    pub display_name: String,
    pub public_key: String,
    pub signature: String,
}

fn alamat_valid(s: &str) -> bool {
    s.len() == 40
        && s.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Router HTTP. Dipisah dari main.rs supaya bisa dipanggil tes tanpa membuka port.
pub fn router(node: Arc<Node>) -> Router {
    let token = std::env::var("OPERATOR_TOKEN").unwrap_or_default();
    let limit = std::env::var("RATE_LIMIT_PER_MINUTE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(120);
    router_with_config(node, token, limit)
}

pub fn router_with_config(
    node: Arc<Node>,
    operator_token: String,
    requests_per_minute: u32,
) -> Router {
    let app_state = Arc::new(ApiState {
        node,
        operator_token,
        requests_per_minute: requests_per_minute.max(1),
        rate_windows: Mutex::new(HashMap::new()),
    });
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/mempool", get(mempool))
        .route("/peers", get(peers_handler))
        .route("/chain", get(chain))
        .route("/transactions", get(transactions))
        .route("/state", get(state))
        .route("/invariant", get(invariant))
        .route("/accounts", post(create_account))
        .route("/accounts/:id/fund", post(fund_account))
        .route("/accounts/:id", get(get_account))
        .route("/profiles", get(list_profiles).post(save_profile))
        .route("/profiles/:address", get(get_profile))
        .route("/tx/submit", post(submit))
        .route("/tx/stage", post(stage_transaction))
        .route("/tx/confirm", post(confirm_transaction))
        .route("/tx/process", post(process))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            app_state.clone(),
            rate_limit,
        ))
        .with_state(app_state)
        .layer(middleware::from_fn(cors))
}

async fn cors(request: Request<axum::body::Body>, next: Next) -> Response {
    let allowed_origin = std::env::var("WEB_ORIGIN").unwrap_or_default();
    let request_origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let allowed = !allowed_origin.is_empty() && request_origin == allowed_origin;

    let mut response = if request.method() == axum::http::Method::OPTIONS {
        if !allowed {
            return StatusCode::FORBIDDEN.into_response();
        }
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };

    if allowed {
        if let Ok(origin) = HeaderValue::try_from(allowed_origin) {
            let headers = response.headers_mut();
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, OPTIONS"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Authorization, Content-Type"),
            );
            headers.insert(header::VARY, HeaderValue::from_static("Origin"));
        }
    }

    response
}

async fn rate_limit(
    State(state): State<Arc<ApiState>>,
    request: Request<axum::body::Body>,
    next: Next,
) -> axum::response::Response {
    let client = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_else(|| "unknown-client".to_string());
    let exceeded = {
        let mut windows = state.rate_windows.lock().unwrap_or_else(|e| e.into_inner());
        windows.retain(|_, (started, _)| started.elapsed() < Duration::from_secs(60));
        let window = windows.entry(client).or_insert_with(|| (Instant::now(), 0));
        if window.1 >= state.requests_per_minute {
            true
        } else {
            window.1 += 1;
            false
        }
    };
    if exceeded {
        eprintln!(
            "{}",
            json!({"level":"warn","event":"rate_limited","path":request.uri().path()})
        );
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"detail":"rate limit exceeded"})),
        )
            .into_response();
    }
    next.run(request).await
}

use axum::response::IntoResponse;

fn operator_authorized(headers: &HeaderMap, configured: &str) -> bool {
    let expected = configured;
    if expected.is_empty() {
        return false;
    }
    let Some(provided) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    expected.len() == provided.len()
        && expected
            .bytes()
            .zip(provided.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

fn unauthorized() -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"detail":"operator token required"})),
    )
}

async fn health(State(state): State<Arc<ApiState>>) -> Json<Value> {
    let node = &state.node;
    Json(json!({ "node": node.node_id(), "status": "ok" }))
}

/// Readiness check for a load balancer/orchestrator; includes a database round trip.
async fn ready(State(state): State<Arc<ApiState>>) -> (StatusCode, Json<Value>) {
    let node = &state.node;
    match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(node.ledger().pool())
        .await
    {
        Ok(_) => (
            StatusCode::OK,
            Json(json!({ "node": node.node_id(), "status": "ready" })),
        ),
        Err(error) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(
                json!({ "node": node.node_id(), "status": "not_ready", "detail": error.to_string() }),
            ),
        ),
    }
}

async fn mempool(State(state): State<Arc<ApiState>>) -> Json<Value> {
    let node = &state.node;
    Json(json!({
        "node": node.node_id(),
        "count": node.mempool_len(),
        "tx_ids": node.mempool_ids(),
    }))
}

async fn peers_handler(State(state): State<Arc<ApiState>>) -> Json<Value> {
    let node = &state.node;
    let mut connected = node.peer_ids();
    connected.sort();
    Json(json!({ "node": node.node_id(), "connected": connected }))
}

async fn chain(State(state): State<Arc<ApiState>>) -> Json<Value> {
    let node = &state.node;
    let c = node.chain();
    Json(json!({
        "node": node.node_id(),
        "length": c.len(),
        "blocks": c.blocks(),
        "valid": c.validate_with(node.authority()).is_ok(),
    }))
}

async fn transactions(State(state): State<Arc<ApiState>>) -> Json<Value> {
    let mut seen = std::collections::HashSet::<String>::new();
    let mut rows = Vec::<Value>::new();
    let node = &state.node;
    let mut queued = node.mempool_transactions();
    queued.sort_by(|a, b| {
        node.is_staged(&b.tx_id)
            .cmp(&node.is_staged(&a.tx_id))
            .then_with(|| b.nonce.cmp(&a.nonce))
    });
    for tx in queued {
        if seen.insert(tx.tx_id.clone()) {
            let status = if node.is_staged(&tx.tx_id) {
                "pending_confirmation"
            } else {
                "pending_validation"
            };
            rows.push(json!({"tx_id":tx.tx_id,"sender":tx.sender,"receiver":tx.receiver,"amount":tx.amount,"nonce":tx.nonce,"status":status,"block_index":null}));
        }
    }
    for tx in node.pending_transactions().iter().rev() {
        if seen.insert(tx.tx_id.clone()) {
            rows.push(json!({"tx_id":tx.tx_id,"sender":tx.sender,"receiver":tx.receiver,"amount":tx.amount,"nonce":tx.nonce,"status":"pending_validation","block_index":null}));
        }
    }
    for block in node.chain().blocks().iter().rev() {
        for tx in block.txs.iter().rev() {
            if seen.insert(tx.tx_id.clone()) {
                rows.push(json!({"tx_id":tx.tx_id,"sender":tx.sender,"receiver":tx.receiver,"amount":tx.amount,"nonce":tx.nonce,"status":"confirmed","block_index":block.index}));
            }
        }
    }
    Json(json!({"transactions":rows}))
}

async fn state(State(state): State<Arc<ApiState>>) -> (StatusCode, Json<Value>) {
    let node = &state.node;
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

async fn invariant(State(state): State<Arc<ApiState>>) -> (StatusCode, Json<Value>) {
    let node = &state.node;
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
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<CreateAccount>,
) -> (StatusCode, Json<Value>) {
    if !operator_authorized(&headers, &state.operator_token) {
        return unauthorized();
    }
    let node = &state.node;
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
    match node
        .ledger()
        .create_account(&req.account_id, req.initial_balance)
        .await
    {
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
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> (StatusCode, Json<Value>) {
    let node = &state.node;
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

fn verify_profile_signature(profile: &SignedProfile) -> Result<(), String> {
    let name = profile.display_name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err("nama harus 1–80 karakter dan tanpa karakter kontrol".into());
    }
    if !alamat_valid(&profile.address) {
        return Err("alamat harus 40 karakter hex huruf kecil".into());
    }
    let scheme = get_scheme("ed25519").map_err(|e| e.to_string())?;
    if scheme
        .address(&profile.public_key)
        .map_err(|e| e.to_string())?
        != profile.address
    {
        return Err("alamat tidak cocok dengan kunci publik".into());
    }
    let canonical = serde_json::to_vec(&json!({
        "address": profile.address,
        "display_name": name,
    }))
    .map_err(|e| e.to_string())?;
    let message = [b"MINILEDGER-PROFILE-V1|".as_slice(), canonical.as_slice()].concat();
    if !scheme
        .verify(&profile.public_key, &message, &profile.signature)
        .map_err(|e| e.to_string())?
    {
        return Err("bukti tanda tangan profil tidak valid".into());
    }
    Ok(())
}

async fn list_profiles(State(state): State<Arc<ApiState>>) -> (StatusCode, Json<Value>) {
    let rows: Result<Vec<(String, String, i64)>, sqlx::Error> = sqlx::query_as(
        "SELECT p.address, p.display_name, a.balance FROM profiles p JOIN accounts a ON a.id = p.address ORDER BY lower(p.display_name), p.address",
    )
    .fetch_all(state.node.ledger().pool())
    .await;
    match rows {
        Ok(profiles) => (
            StatusCode::OK,
            Json(
                json!({"profiles": profiles.into_iter().map(|(address, display_name, balance)| json!({"address":address,"display_name":display_name,"balance":balance})).collect::<Vec<_>>()}),
            ),
        ),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail":error.to_string()})),
        ),
    }
}

async fn get_profile(
    State(state): State<Arc<ApiState>>,
    Path(address): Path<String>,
) -> (StatusCode, Json<Value>) {
    match sqlx::query_as::<_, (String, String, i64)>(
        "SELECT p.address, p.display_name, a.balance FROM profiles p JOIN accounts a ON a.id = p.address WHERE p.address = $1",
    )
    .bind(&address)
    .fetch_optional(state.node.ledger().pool())
    .await
    {
        Ok(Some((address, display_name, balance))) => (
            StatusCode::OK,
            Json(json!({"address":address,"display_name":display_name,"balance":balance})),
        ),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({"detail":"profil belum terdaftar"})),
        ),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail":error.to_string()})),
        ),
    }
}

async fn save_profile(
    State(state): State<Arc<ApiState>>,
    Json(profile): Json<SignedProfile>,
) -> (StatusCode, Json<Value>) {
    if let Err(error) = verify_profile_signature(&profile) {
        return (StatusCode::BAD_REQUEST, Json(json!({"detail":error})));
    }
    let pool = state.node.ledger().pool();
    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"detail":error.to_string()})),
            )
        }
    };
    let name = profile.display_name.trim();
    let result = async {
        sqlx::query("INSERT INTO accounts (id, balance, nonce) VALUES ($1, 0, 0) ON CONFLICT (id) DO NOTHING")
            .bind(&profile.address).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO profiles (address, display_name) VALUES ($1, $2) ON CONFLICT (address) DO UPDATE SET display_name = EXCLUDED.display_name, updated_at = NOW()")
            .bind(&profile.address).bind(name).execute(&mut *tx).await?;
        tx.commit().await
    }.await;
    match result {
        Ok(()) => (
            StatusCode::OK,
            Json(
                json!({"address":profile.address,"display_name":name,"account_created_or_existing":true}),
            ),
        ),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail":error.to_string()})),
        ),
    }
}

async fn fund_account(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<FundAccount>,
) -> (StatusCode, Json<Value>) {
    if !operator_authorized(&headers, &state.operator_token) {
        return unauthorized();
    }
    if !alamat_valid(&id) || body.amount <= 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail":"alamat tidak valid atau nominal harus positif"})),
        );
    }
    match state.node.ledger().fund_account(&id, body.amount).await {
        Ok(true) => (
            StatusCode::OK,
            Json(json!({"account_id":id,"minted":body.amount})),
        ),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({"detail":"akun belum terdaftar"})),
        ),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail":error.to_string()})),
        ),
    }
}

#[derive(Deserialize)]
struct FundAccount {
    amount: i64,
}

async fn submit(
    State(state): State<Arc<ApiState>>,
    Json(tx): Json<SignedTx>,
) -> (StatusCode, Json<Value>) {
    let node = &state.node;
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
        Err(e) => {
            eprintln!(
                "{}",
                json!({"level":"warn","event":"transaction_rejected","tx_id":tx_id,"reason":e.to_string()})
            );
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "detail": e.to_string() })),
            )
        }
    }
}

async fn stage_transaction(
    State(state): State<Arc<ApiState>>,
    Json(tx): Json<SignedTx>,
) -> (StatusCode, Json<Value>) {
    let tx_id = tx.tx_id.clone();
    match state.node.stage(tx).await {
        Ok(true) => (
            StatusCode::ACCEPTED,
            Json(json!({"tx_id":tx_id,"status":"pending_confirmation"})),
        ),
        Ok(false) => (
            StatusCode::OK,
            Json(json!({"tx_id":tx_id,"status":"already_known"})),
        ),
        Err(error @ AdmissionError::Db(_)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail":error.to_string()})),
        ),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail":error.to_string()})),
        ),
    }
}

#[derive(Deserialize)]
struct ConfirmTransaction {
    tx_id: String,
    signature: String,
}

async fn confirm_transaction(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<ConfirmTransaction>,
) -> (StatusCode, Json<Value>) {
    match state
        .node
        .confirm_staged(&body.tx_id, &body.signature)
        .await
    {
        Ok(true) => (
            StatusCode::ACCEPTED,
            Json(json!({"tx_id":body.tx_id,"status":"pending_validation"})),
        ),
        Ok(false) => (
            StatusCode::OK,
            Json(json!({"tx_id":body.tx_id,"status":"pending_validation"})),
        ),
        Err(ConfirmError::InvalidSignature) => (
            StatusCode::FORBIDDEN,
            Json(json!({"detail":"wallet ini tidak berwenang mengonfirmasi transaksi"})),
        ),
        Err(ConfirmError::NotFound) => (
            StatusCode::NOT_FOUND,
            Json(json!({"detail":"transaksi pending tidak ditemukan"})),
        ),
        Err(ConfirmError::NotPending) => (
            StatusCode::CONFLICT,
            Json(json!({"detail":"transaksi sudah tidak menunggu konfirmasi"})),
        ),
        Err(ConfirmError::Database(error)) => {
            eprintln!(
                "{}",
                json!({"level":"error","event":"transaction_confirmation_failed","tx_id":body.tx_id,"reason":error})
            );
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"detail":"konfirmasi transaksi gagal diproses"})),
            )
        }
    }
}

async fn process(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    if !operator_authorized(&headers, &state.operator_token) {
        return unauthorized();
    }
    let node = &state.node;
    let r = node.process().await;
    for rejected in &r.ditolak {
        eprintln!(
            "{}",
            json!({"level":"warn","event":"transaction_rejected_during_processing","tx_id":rejected.tx_id,"reason":rejected.reason})
        );
    }
    (
        StatusCode::OK,
        Json(json!({
            "node": node.node_id(),
            "executed": r.executed,
            "dibuang": r.dibuang,
            "ditolak": r.ditolak,
            "menunggu": r.menunggu,
        })),
    )
}

#[cfg(test)]
mod tests {
    use super::{verify_profile_signature, SignedProfile};
    use crate::signatures::get_scheme;
    use serde_json::json;

    #[test]
    fn profile_signature_binds_display_name_to_wallet_address() {
        let scheme = get_scheme("ed25519").unwrap();
        let seed = "0101010101010101010101010101010101010101010101010101010101010101";
        let public_key = scheme.public_key_from_private(seed).unwrap();
        let address = scheme.address(&public_key).unwrap();
        let name = "Alya";
        let payload = json!({"address":address,"display_name":name});
        let mut message = b"MINILEDGER-PROFILE-V1|".to_vec();
        message.extend(serde_json::to_vec(&payload).unwrap());
        let signature = scheme.sign(seed, &message).unwrap();
        let profile = SignedProfile {
            address: address.clone(),
            display_name: name.into(),
            public_key: public_key.clone(),
            signature: signature.clone(),
        };
        assert!(verify_profile_signature(&profile).is_ok());
        assert!(verify_profile_signature(&SignedProfile {
            display_name: "Nama lain".into(),
            ..profile
        })
        .is_err());
    }
}
