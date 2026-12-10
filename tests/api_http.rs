mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use ledger_in_rust::api::router;
use ledger_in_rust::p2p::Node;
use serde_json::{json, Value};
use std::sync::{Arc, MutexGuard};
use tower::ServiceExt;

const ALAMAT_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ALAMAT_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

async fn app() -> (MutexGuard<'static, ()>, axum::Router) {
    let (guard, pool, _) = common::pool_bersih(5).await;
    let node = Arc::new(Node::new("rs1", ledger_in_rust::ledger::Ledger::new(pool)));
    (guard, router(node))
}

async fn kirim(app: &axum::Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn ambil(app: &axum::Router, path: &str) -> (StatusCode, Value) {
    let req = Request::builder().method("GET").uri(path).body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn genesis_membuat_akun_dan_menambah_minted() {
    let (_g, app) = app().await;
    let (status, body) = kirim(&app, "POST", "/accounts", json!({"account_id": ALAMAT_A, "initial_balance": 100})).await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["balance"], 100);

    let (_, inv) = ambil(&app, "/invariant").await;
    assert_eq!(inv["total_minted"], 100);
    assert_eq!(inv["ok"], true);
}

#[tokio::test]
async fn alamat_bukan_40_hex_ditolak() {
    let (_g, app) = app().await;
    let (status, _) = kirim(&app, "POST", "/accounts", json!({"account_id": "malik", "initial_balance": 100})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn akun_duplikat_ditolak() {
    let (_g, app) = app().await;
    kirim(&app, "POST", "/accounts", json!({"account_id": ALAMAT_A, "initial_balance": 100})).await;
    let (status, _) = kirim(&app, "POST", "/accounts", json!({"account_id": ALAMAT_A, "initial_balance": 50})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn get_akun_mengembalikan_saldo_dan_nonce() {
    let (_g, app) = app().await;
    kirim(&app, "POST", "/accounts", json!({"account_id": ALAMAT_A, "initial_balance": 100})).await;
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
