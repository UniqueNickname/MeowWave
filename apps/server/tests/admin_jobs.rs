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

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "Владелец", PASSWORD)
        .await
        .unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    (database, router)
}

async fn call_key(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    call_with_header(app, method, path, token, key, body, None).await
}

async fn call_with_header(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
    custom: Option<(&str, &str)>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        request = request.header("idempotency-key", key.to_string());
    }
    if let Some((name, value)) = custom {
        request = request.header(name, value);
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

async fn login(router: &Router, name: &str, password: &str) -> Value {
    let (status, body) = call_key(
        router,
        Method::POST,
        "/v1/auth/login",
        None,
        None,
        Some(&json!({
            "username": name,
            "password": password,
            "device": { "id": Uuid::new_v4(), "name": "Smoke laptop", "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body
}

async fn owner_token(router: &Router) -> String {
    login(router, "Владелец", PASSWORD).await["access_token"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn create_user(router: &Router, token: &str, username: &str) -> String {
    let (status, created) = call_key(
        router,
        Method::POST,
        "/v1/admin/users",
        Some(token),
        Some(Uuid::new_v4()),
        Some(&json!({ "username": username, "role": "user" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    // Новая учётка в статусе принудительной ротации; вход и замена пароля
    // переводят её в 'active', как в tests/admin_accounts.rs.
    let temporary = created["temporary_password"].as_str().unwrap();
    let session = login(router, username, temporary).await;
    let user_token = session["access_token"].as_str().unwrap();
    let (status, _) = call_key(
        router,
        Method::POST,
        "/v1/auth/password",
        Some(user_token),
        None,
        Some(&json!({
            "current_password": temporary,
            "new_password": "a replacement synthetic password",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    created["user"]["id"].as_str().unwrap().to_owned()
}

#[path = "admin_jobs/enqueue.rs"]
mod enqueue;

#[path = "admin_jobs/management.rs"]
mod management;

#[path = "admin_jobs/storage_policy.rs"]
mod storage_policy;

#[path = "admin_jobs/storage_nodes.rs"]
mod storage_nodes;

#[path = "admin_jobs/storage_queue.rs"]
mod storage_queue;

#[path = "admin_jobs/storage_batches.rs"]
mod storage_batches;

#[path = "admin_jobs/storage_read.rs"]
mod storage_read;

#[path = "admin_jobs/storage_completion.rs"]
mod storage_completion;

#[path = "admin_jobs/storage_delete.rs"]
mod storage_delete;

#[path = "admin_jobs/storage_fallback.rs"]
mod storage_fallback;

#[path = "admin_jobs/source_statistics.rs"]
mod source_statistics;

#[path = "admin_jobs/storage_acquisition.rs"]
mod storage_acquisition;
