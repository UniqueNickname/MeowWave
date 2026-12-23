use std::sync::Arc;

use axum::{
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use sqlx::SqliteExecutor;
use uuid::Uuid;

use super::login::{AuthFailure, AuthState};

pub(crate) async fn identity<'e>(database: impl SqliteExecutor<'e>) -> Result<Uuid, AuthFailure> {
    let value: String =
        sqlx::query_scalar("SELECT server_id FROM server_identity WHERE singleton=1")
            .fetch_one(database)
            .await?;
    value.parse().map_err(|_| AuthFailure::Unavailable)
}

pub(super) async fn info(State(state): State<Arc<AuthState>>) -> Result<Response, AuthFailure> {
    let id = identity(&state.database).await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"server_id":id,"api_version":"1.0.0"})),
    )
        .into_response())
}
