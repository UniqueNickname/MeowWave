//! Monochrome sessions solved by client Turnstile overlays. Clients push
//! their session after each challenge; Storage nodes read the newest
//! unexpired one, so a fresher challenge always replaces an older session.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

use super::{nodes::authenticate_node, StorageState};
use crate::auth::{authenticate, local_peer, now_ms, AuthFailure};
use crate::operations::respond;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/monochrome-session", post(push))
        .route("/v1/storage/jobs/monochrome-session", post(fetch))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PushInput {
    session: String,
    expires_at: i64,
}

async fn push(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<PushInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !(1..=512).contains(&input.session.chars().count()) {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if input.expires_at <= now {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    sqlx::query(
        "INSERT INTO storage_monochrome_sessions (user_id, session, expires_at, updated_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(user_id) DO UPDATE SET session = excluded.session,
             expires_at = excluded.expires_at, updated_at = excluded.updated_at",
    )
    .bind(&session.user.id)
    .bind(&input.session)
    .bind(input.expires_at)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"session": true}))))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchInput {
    generation: i64,
}

async fn fetch(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<FetchInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    authenticate_node(&mut tx, &headers, input.generation).await?;
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT session, expires_at FROM storage_monochrome_sessions
         WHERE expires_at > ? ORDER BY expires_at DESC LIMIT 1",
    )
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let body = match row {
        Some((session, expires_at)) => {
            json!({"session": session, "expires_at": expires_at})
        }
        None => json!({"session": null}),
    };
    Ok(respond(StatusCode::OK, Some(body)))
}
