use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    login::{local_peer, token_hash, valid_token, AuthFailure, AuthState, IssuedSession},
    now_ms,
    sealed_response::{open, seal},
    session::deleted_credential_fingerprint,
    User,
};

const RETRY_WINDOW_MS: i64 = 30_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Refresh {
    refresh_token: String,
    device_id: Uuid,
    request_id: Uuid,
}

#[derive(sqlx::FromRow)]
struct Current {
    session_id: String,
    expires_at: i64,
    desktop_authorized: bool,
    #[sqlx(flatten)]
    user: User,
}

#[derive(sqlx::FromRow)]
struct Receipt {
    session_id: String,
    request_id: String,
    retry_until: i64,
    sealed_response: Option<Vec<u8>>,
    is_latest: bool,
    user_unchanged: bool,
}

pub(super) async fn refresh(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    input: Result<Json<Refresh>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let token = Zeroizing::new(input.refresh_token);
    if !valid_token(&token) {
        return Err(AuthFailure::Expired);
    }

    let hash = token_hash(&token);
    let device_id = input.device_id.to_string();
    let request_id = input.request_id.to_string();
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let deleted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM deleted_account_credentials WHERE fingerprint = ?)",
    )
    .bind(deleted_credential_fingerprint(&hash, Some(&device_id)))
    .fetch_one(&mut *transaction)
    .await?;
    if deleted {
        return Err(AuthFailure::AccountDeleted);
    }
    let current: Option<Current> = sqlx::query_as(
        "SELECT s.id AS session_id, s.expires_at, s.desktop_authorized, u.id, u.username, u.role, u.status, u.version
         FROM sessions s JOIN devices d ON d.id = s.device_id AND d.user_id = s.user_id
         JOIN users u ON u.id = s.user_id
         WHERE s.refresh_hash = ? AND s.device_id = ? AND s.expires_at > ?
           AND s.revoked_at IS NULL AND d.revoked_at IS NULL AND u.status = 'active'",
    )
    .bind(&hash)
    .bind(&device_id)
    .bind(now)
    .fetch_optional(&mut *transaction)
    .await?;

    if let Some(current) = current {
        let issued = rotate(
            &state,
            &mut transaction,
            current,
            &input.device_id,
            &request_id,
            &hash,
            now,
        )
        .await?;
        transaction.commit().await?;
        return Ok(issued.into_response());
    }

    // Only the exact current refresh credential and its original device may
    // distinguish natural expiry from revocation. None of these states may
    // issue tokens. Unknown or reused credentials keep the generic 401.
    let known: Option<String> = sqlx::query_scalar(
        "SELECT CASE
           WHEN u.status = 'blocked' THEN 'blocked'
           WHEN d.revoked_at IS NOT NULL THEN 'device_revoked'
           WHEN s.revoked_at IS NOT NULL OR u.status != 'active' THEN 'revoked'
           WHEN s.expires_at <= ?3 THEN 'expired'
           ELSE 'unknown' END
         FROM sessions s JOIN devices d ON d.id = s.device_id AND d.user_id = s.user_id
         JOIN users u ON u.id = s.user_id
         WHERE s.refresh_hash = ?1 AND s.device_id = ?2",
    )
    .bind(&hash)
    .bind(&device_id)
    .bind(now)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some(reason) = known {
        return Err(match reason.as_str() {
            "blocked" => AuthFailure::AccountBlocked,
            "device_revoked" => AuthFailure::DeviceRevoked,
            "revoked" => AuthFailure::SessionRevoked,
            "expired" => AuthFailure::ReauthRequired,
            _ => AuthFailure::Expired,
        });
    }

    let receipt: Receipt = sqlx::query_as(
        "SELECT r.session_id, r.request_id, r.retry_until, r.sealed_response,
                COALESCE(s.previous_refresh_hash = r.token_hash, 0) AS is_latest,
                u.version = r.user_version AS user_unchanged
         FROM refresh_receipts r JOIN sessions s ON s.id = r.session_id
         JOIN devices d ON d.id = s.device_id AND d.user_id = s.user_id
         JOIN users u ON u.id = s.user_id
         WHERE r.token_hash = ? AND s.device_id = ? AND s.expires_at > ?
           AND s.revoked_at IS NULL AND d.revoked_at IS NULL AND u.status = 'active'",
    )
    .bind(&hash)
    .bind(&device_id)
    .bind(now)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AuthFailure::Expired)?;

    if receipt.request_id == request_id && receipt.retry_until > now {
        if !receipt.is_latest || !receipt.user_unchanged {
            return Err(AuthFailure::Expired);
        }
        let sealed = receipt.sealed_response.ok_or(AuthFailure::Unavailable)?;
        let body = open(&state.refresh_cipher, &sealed, &hash)?;
        transaction.commit().await?;
        return Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response());
    }

    sqlx::query("UPDATE sessions SET revoked_at = ? WHERE id = ?")
        .bind(now)
        .bind(&receipt.session_id)
        .execute(&mut *transaction)
        .await?;
    clear_response(&mut transaction, &receipt.session_id).await?;
    transaction.commit().await?;
    Err(AuthFailure::Expired)
}

async fn rotate(
    state: &AuthState,
    transaction: &mut Transaction<'_, Sqlite>,
    current: Current,
    device_id: &Uuid,
    request_id: &str,
    hash: &[u8],
    now: i64,
) -> Result<IssuedSession, AuthFailure> {
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM refresh_receipts WHERE session_id = ? AND request_id = ?)",
    )
    .bind(&current.session_id)
    .bind(request_id)
    .fetch_one(&mut **transaction)
    .await?;
    if used {
        return Err(AuthFailure::Conflict);
    }
    let mut issued = IssuedSession::new(state, &current.user, *device_id, now, current.expires_at)?;
    issued.set_desktop_authorized(current.desktop_authorized);
    let sealed = seal(&state.refresh_cipher, &issued.body, hash)?;
    clear_response(transaction, &current.session_id).await?;
    sqlx::query(
        "DELETE FROM account_pairings WHERE expires_at <= ?1 AND COALESCE(receipt_until, 0) <= ?1",
    )
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    sqlx::query("UPDATE account_pairings SET receipt=NULL,receipt_until=NULL WHERE receipt_until<=? OR issued_session_id=?")
        .bind(now).bind(&current.session_id).execute(&mut **transaction).await?;
    sqlx::query("DELETE FROM refresh_receipts WHERE expires_at <= ?")
        .bind(now)
        .execute(&mut **transaction)
        .await?;
    sqlx::query("UPDATE refresh_receipts SET sealed_response = NULL WHERE retry_until <= ? AND sealed_response IS NOT NULL")
        .bind(now)
        .execute(&mut **transaction)
        .await?;
    sqlx::query(
        "INSERT INTO refresh_receipts (token_hash, session_id, request_id, user_version, expires_at, retry_until, sealed_response)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(hash)
    .bind(&current.session_id)
    .bind(request_id)
    .bind(current.user.version)
    .bind(current.expires_at)
    .bind((now + RETRY_WINDOW_MS).min(current.expires_at))
    .bind(sealed)
    .execute(&mut **transaction)
    .await?;
    sqlx::query(
        "UPDATE sessions SET previous_refresh_hash = refresh_hash, refresh_hash = ?, access_hash = ?, access_expires_at = ? WHERE id = ?",
    )
    .bind(&issued.refresh_hash)
    .bind(&issued.access_hash)
    .bind(issued.access_expires_at)
    .bind(&current.session_id)
    .execute(&mut **transaction)
    .await?;
    sqlx::query("UPDATE devices SET last_seen = ? WHERE id = ? AND user_id = ?")
        .bind(now)
        .bind(device_id.to_string())
        .bind(&current.user.id)
        .execute(&mut **transaction)
        .await?;
    Ok(issued)
}

async fn clear_response(
    transaction: &mut Transaction<'_, Sqlite>,
    session_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE refresh_receipts SET sealed_response = NULL WHERE session_id = ? AND sealed_response IS NOT NULL")
        .bind(session_id)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}
