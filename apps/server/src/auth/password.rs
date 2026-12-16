use std::{net::SocketAddr, sync::Arc};

use argon2::{
    password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier},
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
    now_ms,
    session::authenticate,
    valid_password,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PasswordChange {
    current_password: String,
    new_password: String,
}

pub(super) async fn change_password(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<PasswordChange>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let current = Zeroizing::new(input.current_password);
    let replacement = Zeroizing::new(input.new_password);
    if !valid_password(&current) || !valid_password(&replacement) {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&state.database, &headers, now).await?;
    // The reset status allows the owner only to change the password,
    // revoke the session, and read the own account.
    if !matches!(
        session.user.status.as_str(),
        "active" | "must_change_password"
    ) {
        return Err(AuthFailure::Forbidden);
    }
    let stored: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
        .bind(&session.user.id)
        .fetch_optional(&state.database)
        .await?
        .ok_or(AuthFailure::Expired)?;

    let permit = state.password_checks.reserve_password_check()?;
    let (password, hash) = (current.clone(), stored.clone());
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
    let permit = state.password_checks.reserve_password_check()?;
    let password = replacement.clone();
    let replacement_hash = tokio::task::spawn_blocking(move || {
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
    let updated = sqlx::query(
        "UPDATE users
         SET password_hash = ?,
             status = CASE WHEN status = 'must_change_password' THEN 'active' ELSE status END,
             version = version + 1,
             updated_at = ?
         WHERE id = ? AND password_hash = ? AND status IN ('active', 'must_change_password')",
    )
    .bind(&replacement_hash)
    .bind(now)
    .bind(&session.user.id)
    .bind(&stored)
    .execute(&mut *transaction)
    .await?;
    // A concurrent reset or block changed the row between the checks.
    if updated.rows_affected() == 0 {
        return Err(AuthFailure::Credentials);
    }
    sqlx::query(
        "INSERT INTO audit_log (id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
         VALUES (?, ?, 'password_change', 'user', ?, ?, 'success', ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&session.user.id)
    .bind(&session.user.id)
    .bind(Uuid::new_v4().to_string())
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok((
        axum::http::StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}
