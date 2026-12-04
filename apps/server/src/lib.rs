use std::{path::Path, time::Duration};

use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
    SqlitePool,
};
use uuid::Uuid;

pub fn sqlite_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
}

pub fn health_router(database: SqlitePool) -> Router {
    Router::new()
        .route("/health/live", get(healthy))
        .route("/health/ready", get(readiness))
        .with_state(database)
}

async fn healthy() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

async fn readiness(State(database): State<SqlitePool>) -> Response {
    let check = sqlx::query("SELECT name FROM sqlite_schema LIMIT 1").fetch_optional(&database);
    if matches!(
        tokio::time::timeout(Duration::from_secs(1), check).await,
        Ok(Ok(_))
    ) {
        return healthy().await.into_response();
    }

    let request_id = Uuid::new_v4().to_string();
    eprintln!(
        "{}",
        json!({
            "operation": "readiness",
            "code": "SERVICE_UNAVAILABLE",
            "request_id": request_id
        })
    );
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::RETRY_AFTER, "1")],
        Json(json!({
            "code": "SERVICE_UNAVAILABLE",
            "request_id": request_id,
            "retryable": true
        })),
    )
        .into_response()
}
