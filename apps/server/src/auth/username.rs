use std::{net::SocketAddr, sync::Arc};

use argon2::{
    password_hash::{phc::PasswordHash, PasswordVerifier},
    Argon2,
};
use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    login::{local_peer, AuthFailure, AuthState},
    normalize_username, now_ms,
    session::authenticate,
    valid_password, User,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UsernameChange {
    username: String,
    current_password: String,
}

pub(super) async fn change_username(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<UsernameChange>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    let source = local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let (name, key) = normalize_username(&input.username).ok_or(AuthFailure::Validation)?;
    let password = Zeroizing::new(input.current_password);
    if !valid_password(&password) {
        return Err(AuthFailure::Validation);
    }
    let session = authenticate(
        &state.database,
        &headers,
        now_ms().ok_or(AuthFailure::Unavailable)?,
    )
    .await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    let (stored, old_key): (String, String) =
        sqlx::query_as("SELECT password_hash, username_key FROM users WHERE id=?")
            .bind(&session.user.id)
            .fetch_optional(&state.database)
            .await?
            .ok_or(AuthFailure::Expired)?;
    state.password_checks.record_attempt(source, &old_key)?;
    let permit = state.password_checks.reserve_password_check()?;
    let hash = stored.clone();
    let verified = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .map_err(|_| AuthFailure::Unavailable)?;
    if !verified {
        return Err(AuthFailure::Credentials);
    }

    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    // Recheck the session under the write lock: a concurrent revoke/reset or
    // rename must not allow an old credential to overwrite another change.
    let current = authenticate(&mut *tx, &headers, now).await?;
    if current.user.status != "active" || current.session_id != session.session_id {
        return Err(AuthFailure::Forbidden);
    }
    if current.user.version != session.user.version {
        return Err(AuthFailure::SyncConflict);
    }
    if current.user.username == name {
        tx.commit().await?;
        return Ok(([(header::CACHE_CONTROL, "no-store")], Json(current.user)).into_response());
    }
    let updated: Option<User> = sqlx::query_as(
        "UPDATE users SET username=?, username_key=?, version=version+1, updated_at=?
          WHERE id=? AND version=? AND password_hash=? AND status='active'
            AND NOT EXISTS(SELECT 1 FROM users WHERE username_key=? AND id<>?)
          RETURNING id, username, role, status, version",
    )
    .bind(name)
    .bind(&key)
    .bind(now)
    .bind(&current.user.id)
    .bind(current.user.version)
    .bind(&stored)
    .bind(&key)
    .bind(&current.user.id)
    .fetch_optional(&mut *tx)
    .await?;
    let user = updated.ok_or(AuthFailure::UsernameTaken)?;
    sqlx::query(
        "INSERT INTO user_device_name_seeds(user_id, username_key) VALUES (?,?)
         ON CONFLICT(user_id) DO NOTHING",
    )
    .bind(&user.id)
    .bind(old_key)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO audit_log(id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
         VALUES(?,?,'username_change','user',?,?,'success',?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&user.id)
    .bind(&user.id)
    .bind(Uuid::new_v4().to_string())
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(user)).into_response())
}
