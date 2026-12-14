mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use ledger_in_rust::api::router_with_config;
use ledger_in_rust::p2p::Node;
use ledger_in_rust::signatures::{get_scheme, SignatureScheme};
use serde_json::{json, Value};
use std::sync::{Arc, MutexGuard};
use tower::ServiceExt;

const ALAMAT_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ALAMAT_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OPERATOR_TOKEN: &str = "test-operator-token";

async fn app() -> (MutexGuard<'static, ()>, axum::Router) {
    let (guard, pool, _) = common::pool_bersih(5).await;
    let node = Arc::new(Node::new("rs1", ledger_in_rust::ledger::Ledger::new(pool)));
    (guard, router_with_config(node, OPERATOR_TOKEN.into(), 120))
}

async fn app_with_rate_limit(limit: u32) -> (MutexGuard<'static, ()>, axum::Router) {
    let (guard, pool, _) = common::pool_bersih(5).await;
    let node = Arc::new(Node::new("rs1", ledger_in_rust::ledger::Ledger::new(pool)));
    (
        guard,
        router_with_config(node, OPERATOR_TOKEN.into(), limit),
    )
}

#[tokio::test]
async fn cors_hanya_mengizinkan_origin_website_yang_dikonfigurasi() {
    let (_g, app) = app().await;
    let previous = std::env::var("WEB_ORIGIN").ok();
    std::env::set_var("WEB_ORIGIN", "https://ledger-staging.pages.dev");

    let allowed = Request::builder()
        .method("OPTIONS")
        .uri("/accounts")
        .header("origin", "https://ledger-staging.pages.dev")
        .header("access-control-request-method", "POST")
        .header(
            "access-control-request-headers",
            "authorization,content-type",
        )
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(allowed).await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .unwrap(),
        "https://ledger-staging.pages.dev"
    );

    let denied = Request::builder()
        .method("OPTIONS")
        .uri("/accounts")
        .header("origin", "https://attacker.example")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(denied).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    match previous {
        Some(value) => std::env::set_var("WEB_ORIGIN", value),
        None => std::env::remove_var("WEB_ORIGIN"),
    }
}

async fn kirim(app: &axum::Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {OPERATOR_TOKEN}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn endpoint_operator_menolak_request_tanpa_token() {
    let (_g, app) = app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/accounts")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"account_id":ALAMAT_A,"initial_balance":100}).to_string(),
        ))
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn endpoint_process_menolak_request_tanpa_token() {
    let (_g, app) = app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/tx/process")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rate_limit_mengembalikan_429_setelah_kuota_tercapai() {
    let (_g, app) = app_with_rate_limit(1).await;
    let (first, _) = ambil(&app, "/health").await;
    let (second, _) = ambil(&app, "/health").await;
    assert_eq!(first, StatusCode::OK);
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn body_lebih_dari_satu_mib_ditolak() {
    let (_g, app) = app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/tx/submit")
        .header("content-type", "application/json")
        .body(Body::from(vec![b'a'; 1024 * 1024 + 1]))
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

async fn ambil(app: &axum::Router, path: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("GET")
        .uri(path)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn genesis_membuat_akun_dan_menambah_minted() {
    let (_g, app) = app().await;
    let (status, body) = kirim(
        &app,
        "POST",
        "/accounts",
        json!({"account_id": ALAMAT_A, "initial_balance": 100}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["balance"], 100);

    let (_, inv) = ambil(&app, "/invariant").await;
    assert_eq!(inv["total_minted"], 100);
    assert_eq!(inv["ok"], true);
}

#[tokio::test]
async fn alamat_bukan_40_hex_ditolak() {
    let (_g, app) = app().await;
    let (status, _) = kirim(
        &app,
        "POST",
        "/accounts",
        json!({"account_id": "malik", "initial_balance": 100}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn akun_duplikat_ditolak() {
    let (_g, app) = app().await;
    kirim(
        &app,
        "POST",
        "/accounts",
        json!({"account_id": ALAMAT_A, "initial_balance": 100}),
    )
    .await;
    let (status, _) = kirim(
        &app,
        "POST",
        "/accounts",
        json!({"account_id": ALAMAT_A, "initial_balance": 50}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn get_akun_mengembalikan_saldo_dan_nonce() {
    let (_g, app) = app().await;
    kirim(
        &app,
        "POST",
        "/accounts",
        json!({"account_id": ALAMAT_A, "initial_balance": 100}),
    )
    .await;
    let (status, body) = ambil(&app, &format!("/accounts/{ALAMAT_A}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["balance"], 100);
    assert_eq!(body["nonce"], 0);
}

#[tokio::test]
async fn get_akun_tidak_ada_404() {
    let (_g, app) = app().await;
    let (status, _) = ambil(&app, &format!("/accounts/{ALAMAT_B}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn profil_bertanda_tangan_membuat_akun_nol_dan_bisa_diperbarui() {
    let (_g, app) = app().await;
    let scheme = get_scheme("ed25519").unwrap();
    let seed = "0101010101010101010101010101010101010101010101010101010101010101";
    let public_key = scheme.public_key_from_private(seed).unwrap();
    let address = scheme.address(&public_key).unwrap();

    async fn signed_profile(
        scheme: &dyn SignatureScheme,
        seed: &str,
        address: &str,
        public_key: &str,
        display_name: &str,
    ) -> Value {
        let payload = json!({ "address": address, "display_name": display_name });
        let mut message = b"MINILEDGER-PROFILE-V1|".to_vec();
        message.extend(serde_json::to_vec(&payload).unwrap());
        json!({
            "address": address,
            "display_name": display_name,
            "public_key": public_key,
            "signature": scheme.sign(seed, &message).unwrap(),
        })
    }

    let (status, _) = kirim(
        &app,
        "POST",
        "/profiles",
        signed_profile(scheme.as_ref(), seed, &address, &public_key, "Alya").await,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, profile) = ambil(&app, &format!("/profiles/{address}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(profile["display_name"], "Alya");
    let (status, account) = ambil(&app, &format!("/accounts/{address}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(account["balance"], 0);

    let (status, _) = kirim(
        &app,
        "POST",
        "/profiles",
        signed_profile(scheme.as_ref(), seed, &address, &public_key, "Alya Baru").await,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, profile) = ambil(&app, &format!("/profiles/{address}")).await;
    assert_eq!(profile["display_name"], "Alya Baru");
    let (_, invariant) = ambil(&app, "/invariant").await;
    assert_eq!(invariant["total_minted"], 0);
    assert_eq!(invariant["ok"], true);
}

#[tokio::test]
async fn menambah_saldo_demo_memerlukan_token_dan_menjaga_invarian() {
    let (_g, app) = app().await;
    kirim(
        &app,
        "POST",
        "/accounts",
        json!({"account_id": ALAMAT_A, "initial_balance": 0}),
    )
    .await;
    let (status, _) = kirim(
        &app,
        "POST",
        &format!("/accounts/{ALAMAT_A}/fund"),
        json!({"amount": 25}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, account) = ambil(&app, &format!("/accounts/{ALAMAT_A}")).await;
    assert_eq!(account["balance"], 25);
    let (_, invariant) = ambil(&app, "/invariant").await;
    assert_eq!(invariant["total_minted"], 25);
    assert_eq!(invariant["ok"], true);
}
