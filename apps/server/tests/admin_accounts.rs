#[path = "support/desktop_fixture.rs"]
mod desktop_fixture;

use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    Router,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "a synthetic owner password";
const REPLACEMENT: &str = "a replacement synthetic password";

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "Владелец", PASSWORD)
        .await
        .unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    let router = desktop_fixture::with_operator(router, database.clone());
    (database, router)
}

async fn call(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    call_key(app, method, path, token, None, body).await
}

async fn call_key(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    call_key_from(
        app,
        method,
        path,
        token,
        key,
        body,
        "127.0.0.1:1234".parse::<SocketAddr>().unwrap(),
    )
    .await
}

// The login limiter keys on the source address, so tests that need more than
// five attempts reuse other loopback addresses.
async fn call_key_from(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
    peer: SocketAddr,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo(peer));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        request = request.header("idempotency-key", key.to_string());
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => request.body(Body::empty()).unwrap(),
    };
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}

async fn login(
    router: &Router,
    name: &str,
    password: &str,
    device_id: Uuid,
) -> (StatusCode, Value) {
    login_from(router, name, password, device_id, "127.0.0.1:1234").await
}

async fn login_from(
    router: &Router,
    name: &str,
    password: &str,
    device_id: Uuid,
    peer: &str,
) -> (StatusCode, Value) {
    call_key_from(
        router,
        Method::POST,
        "/v1/auth/login",
        None,
        None,
        Some(&json!({
            "username": name,
            "password": password,
            "device": { "id": device_id, "name": "Smoke laptop", "platform": "windows" }
        })),
        peer.parse::<SocketAddr>().unwrap(),
    )
    .await
}

async fn create(router: &Router, token: &str, username: &str, role: &str) -> (StatusCode, Value) {
    call_key(
        router,
        Method::POST,
        "/v1/admin/users",
        Some(token),
        Some(Uuid::new_v4()),
        Some(&json!({ "username": username, "role": role })),
    )
    .await
}

// Activates a freshly issued account: sign in with the temporary password and
// replace it, which clears the forced-rotation status.
async fn activate(router: &Router, username: &str, temporary: &str) -> String {
    let device = Uuid::new_v4();
    let (status, session) = login(router, username, temporary, device).await;
    assert_eq!(status, StatusCode::OK);
    let token = session["access_token"].as_str().unwrap().to_owned();
    let (status, _) = call(
        router,
        Method::POST,
        "/v1/auth/password",
        Some(&token),
        Some(&json!({
            "current_password": temporary,
            "new_password": REPLACEMENT,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    if session["user"]["role"] == "admin" {
        let (status, active) = login(router, username, REPLACEMENT, device).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(active["desktop_authorized"], true);
        return active["access_token"].as_str().unwrap().to_owned();
    }
    token
}

#[path = "admin_accounts/deletion.rs"]
mod deletion;

#[path = "admin_accounts/access_and_creation.rs"]
mod access_and_creation;

#[path = "admin_accounts/account_updates.rs"]
mod account_updates;

#[path = "admin_accounts/devices_and_paging.rs"]
mod devices_and_paging;
