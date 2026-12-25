// Integration test target: cargo test -p meowwave-server --test monochrome_session
use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    Router,
};
use meowwave_server::auth::{auth_router, bootstrap_admin};
use meowwave_server::open_database;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "a synthetic account password";
/// 43 URL-safe characters, as `valid_token` requires.
const CREDENTIAL: &str = "aA9_aA9_aA9_aA9_aA9_aA9_aA9_aA9_aA9_aA9_aA9";
const FAR_FUTURE_MS: i64 = 4_000_000_000_000;

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "Владелец", PASSWORD)
        .await
        .unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO storage_nodes (id, credential_hash, endpoint, generation)
         VALUES ('node', ?, 'https://storage.example', 1)",
    )
    .bind(Sha256::digest(CREDENTIAL.as_bytes()).to_vec())
    .execute(&database)
    .await
    .unwrap();
    (database, router)
}

async fn call(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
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
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

async fn fetch(app: &Router) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        "/v1/storage/jobs/monochrome-session",
        Some(CREDENTIAL),
        Some(json!({"generation": 1})),
    )
    .await
}

async fn push(app: &Router, token: &str, value: &str, expires_at: i64) -> StatusCode {
    call(
        app,
        Method::POST,
        "/v1/storage/monochrome-session",
        Some(token),
        Some(json!({"session": value, "expires_at": expires_at})),
    )
    .await
    .0
}

#[tokio::test]
async fn nodes_read_the_newest_unexpired_session_after_a_client_push() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;

    let device = Uuid::new_v4();
    let (_, session) = call(
        &router,
        Method::POST,
        "/v1/auth/login",
        None,
        Some(json!({
            "username": "ВЛАДЕЛЕЦ",
            "password": PASSWORD,
            "device": { "id": device, "name": "Smoke laptop", "platform": "windows" }
        })),
    )
    .await;
    let access = session["access_token"].as_str().unwrap().to_owned();

    let (status, body) = fetch(&router).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["session"].is_null());

    assert_eq!(
        push(&router, &access, "stale", FAR_FUTURE_MS - 1).await,
        StatusCode::OK
    );
    assert_eq!(
        push(&router, &access, "expired", 1).await,
        StatusCode::BAD_REQUEST
    );

    assert_eq!(
        push(&router, &access, "fresh", FAR_FUTURE_MS).await,
        StatusCode::OK
    );
    let (status, body) = fetch(&router).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["session"], "fresh");

    sqlx::query("UPDATE storage_monochrome_sessions SET expires_at = 1")
        .execute(&database)
        .await
        .unwrap();
    let (status, body) = fetch(&router).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["session"].is_null());
}
