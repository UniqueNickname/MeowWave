use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use meowwave_server::{health_router, sqlite_options};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

async fn get(app: &Router, path: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    let status = response.status();
    if status == StatusCode::SERVICE_UNAVAILABLE {
        assert_eq!(response.headers()[header::RETRY_AFTER], "1");
    }
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn readiness_requires_sqlite_while_liveness_only_requires_the_process() {
    let directory = tempfile::tempdir().unwrap();
    let pool = SqlitePoolOptions::new()
        .connect_with(sqlite_options(&directory.path().join("health.sqlite")))
        .await
        .unwrap();
    let app = health_router(pool.clone());

    for path in ["/health/live", "/health/ready"] {
        assert_eq!(
            get(&app, path).await,
            (StatusCode::OK, json!({"status": "ok"}))
        );
    }

    pool.close().await;
    assert_eq!(
        get(&app, "/health/live").await,
        (StatusCode::OK, json!({"status": "ok"}))
    );
    let (status, body) = get(&app, "/health/ready").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let request_id = body["request_id"].as_str().unwrap();
    assert!(Uuid::parse_str(request_id).is_ok());
    assert_eq!(
        body,
        json!({
            "code": "SERVICE_UNAVAILABLE",
            "request_id": request_id,
            "retryable": true
        })
    );
}
