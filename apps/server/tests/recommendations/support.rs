#[path = "../support/desktop_fixture.rs"]
mod desktop_fixture;

use axum::body::to_bytes;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::header;
use axum::http::Method;
use axum::http::Request;
use axum::http::StatusCode;
use axum::Router;
use meowwave_server::auth::auth_router;
use meowwave_server::auth::bootstrap_admin;
use meowwave_server::open_database;
use serde_json::json;
use serde_json::Value;
use sqlx::SqlitePool;
use std::net::SocketAddr;
use std::path::Path;
use tower::ServiceExt;
use uuid::Uuid;

// Every fixture has its own SQLite database, but production deliberately has
// one process-wide vector scan slot. Isolate generation requests from other
// test fixtures, not the actual retrieval or its assertions. Contention is
// tested explicitly in the vector search unit tests.
static RECOMMENDATION_REQUESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) const PASSWORD: &str = "a synthetic account password";
pub(super) async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "Владелец", PASSWORD)
        .await
        .unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    let router = with_operator(router, database.clone());
    (database, router)
}
pub(super) fn with_operator(router: Router, database: SqlitePool) -> Router {
    desktop_fixture::with_operator(router, database)
}
pub(super) async fn login(router: &Router, name: &str, device_id: Uuid) -> String {
    let request = Request::post("/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
        .body(Body::from(
            json!({
                "username": name,
                "password": PASSWORD,
                "device": { "id": device_id, "name": "Smoke laptop", "platform": "windows" }
            })
            .to_string(),
        ))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let session: Value = serde_json::from_slice(&body).unwrap();
    session["access_token"].as_str().unwrap().to_owned()
}
pub(super) async fn call(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let _recommendation_request = if path.starts_with("/v1/me/recommendations/") {
        Some(RECOMMENDATION_REQUESTS.lock().await)
    } else {
        None
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        builder = builder.header("idempotency-key", key.to_string());
    }
    let request = if let Some(body) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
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
pub(super) async fn user_id(database: &SqlitePool, name: &str) -> String {
    sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(name)
        .fetch_one(database)
        .await
        .unwrap()
}
