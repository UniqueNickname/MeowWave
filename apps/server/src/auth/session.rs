use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use sqlx::SqliteExecutor;
use uuid::Uuid;

use super::{
    login::{local_peer, token_hash, valid_token, AuthFailure, AuthState},
    now_ms, User,
};

#[derive(sqlx::FromRow)]
pub(super) struct Session {
    session_id: String,
    pub(super) device_id: String,
    #[sqlx(flatten)]
    pub(super) user: User,
}

pub(super) async fn current_user(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&state.database, &headers, now).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(session.user)).into_response())
}

pub(super) async fn logout(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&state.database, &headers, now).await?;
    sqlx::query("UPDATE sessions SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
        .bind(now)
        .bind(session.session_id)
        .execute(&state.database)
        .await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}

pub(super) async fn authenticate<'e>(
    database: impl SqliteExecutor<'e>,
    headers: &HeaderMap,
    now: i64,
) -> Result<Session, AuthFailure> {
    let token = bearer_token(headers).ok_or(AuthFailure::Expired)?;
    sqlx::query_as(
        "SELECT s.id AS session_id, s.device_id, u.id, u.username, u.role, u.status, u.version
         FROM sessions s
         JOIN devices d ON d.id = s.device_id AND d.user_id = s.user_id
         JOIN users u ON u.id = s.user_id
         WHERE s.access_hash = ? AND s.access_expires_at > ? AND s.expires_at > ?
           AND s.revoked_at IS NULL AND d.revoked_at IS NULL AND u.status != 'blocked'",
    )
    .bind(token_hash(token))
    .bind(now)
    .bind(now)
    .fetch_optional(database)
    .await?
    .ok_or(AuthFailure::Expired)
}

pub(crate) struct ActiveAccount {
    pub(crate) user_id: String,
    pub(crate) device_id: String,
    pub(crate) role: String,
}

pub(crate) async fn require_active<'e>(
    database: impl SqliteExecutor<'e>,
    headers: &HeaderMap,
) -> Result<ActiveAccount, AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(database, headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    Ok(ActiveAccount {
        user_id: session.user.id,
        device_id: session.device_id,
        role: session.user.role,
    })
}

pub(crate) fn idempotency_key(headers: &HeaderMap) -> Option<Uuid> {
    let mut keys = headers.get_all("idempotency-key").iter();
    let key = keys.next()?.to_str().ok()?.parse().ok()?;
    keys.next().is_none().then_some(key)
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let (scheme, token) = values.next()?.to_str().ok()?.split_once(' ')?;
    (values.next().is_none() && scheme.eq_ignore_ascii_case("Bearer") && valid_token(token))
        .then_some(token)
}
