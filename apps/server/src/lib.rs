use std::time::Duration;

use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

#[cfg(test)]
extern crate self as meowwave_server;
#[cfg(test)]
#[path = "../tests/support/desktop_fixture.rs"]
mod desktop_fixture;

mod admin;
mod ai;
mod app;
pub mod auth;
mod backups;
mod catalog;
mod collection;
pub mod config;
mod database;
mod imports;
pub mod metadata;
mod operations;
mod playlists;
mod preferences;
mod rate_limit;
mod recommendations;
pub mod restore;
mod scheduler;
mod source_policy;
mod storage_coordination;
mod sync;
mod vector_math;
pub use database::{open_database, sqlite_options};
pub use scheduler::{run_snapshot_jobs, Scheduler};
pub use sync::run_taste_refresh;

/// Effective opt-in for shared lyrics, after loading local configuration.
pub fn shared_lyrics_enabled() -> bool {
    storage_coordination::shared_lyrics_enabled()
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
