use std::{net::SocketAddr, sync::Arc};

use argon2::{password_hash::PasswordHasher, Argon2};
use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use sqlx::SqliteExecutor;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    create_preferences,
    login::{
        local_peer, store_device_session, token_hash, valid_token, AuthFailure, AuthState, Device,
        IssuedSession,
    },
    normalize_username, now_ms, valid_password, User,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registration {
    invite: String,
    username: String,
    password: String,
    device: Device,
}

pub(super) async fn register(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    input: Result<Json<Registration>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    let source = local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let (username, username_key) =
        normalize_username(&input.username).ok_or(AuthFailure::Validation)?;
    let password = Zeroizing::new(input.password);
    if !valid_password(&password) || !input.device.is_valid() {
        return Err(AuthFailure::Validation);
    }
    state
        .password_checks
        .record_attempt(source, &username_key)?;
    let invite = Zeroizing::new(input.invite);
    if !valid_token(&invite) {
        return Err(AuthFailure::Credentials);
    }
    let hash = token_hash(&invite);
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    active_invite(&state.database, &hash, now).await?;

    let permit = state.password_checks.reserve_password_check()?;
    let password_hash = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
    })
    .await
    .map_err(|_| AuthFailure::Unavailable)?
    .map_err(|_| AuthFailure::Unavailable)?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let invite_id = active_invite(&mut *transaction, &hash, now).await?;
    let user: User = sqlx::query_as(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'user', 'active', 1, ?5, ?5)
         ON CONFLICT(username_key) DO NOTHING RETURNING id, username, role, status, version",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(username)
    .bind(&username_key)
    .bind(password_hash)
    .bind(now)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AuthFailure::UsernameTaken)?;
    create_preferences(&mut *transaction, &user.id).await?;
    let mut device = input.device;
    device
        .resolve_identity(&mut transaction, &user, &username_key)
        .await?;
    let issued = IssuedSession::initial(&state, &user, device.id, now)?;
    store_device_session(&mut transaction, &user, device, now, &issued).await?;
    sqlx::query("UPDATE invites SET used_by = ?, used_at = ? WHERE id = ?")
        .bind(&user.id)
        .bind(now)
        .bind(&invite_id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("UPDATE invite_receipts SET sealed_response = NULL WHERE invite_id = ? AND sealed_response IS NOT NULL")
        .bind(&invite_id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "INSERT INTO audit_log (id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
         VALUES (?, ?, 'consume_invite', 'invite', ?, ?, 'success', ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&user.id)
    .bind(invite_id)
    .bind(Uuid::new_v4().to_string())
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let mut response = issued.into_response();
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

async fn active_invite<'e>(
    database: impl SqliteExecutor<'e>,
    hash: &[u8],
    now: i64,
) -> Result<String, AuthFailure> {
    sqlx::query_scalar(
        "SELECT id FROM invites WHERE token_hash = ? AND expires_at > ? AND used_at IS NULL AND revoked_at IS NULL",
    )
    .bind(hash)
    .bind(now)
    .fetch_optional(database)
    .await?
    .ok_or(AuthFailure::Credentials)
}
