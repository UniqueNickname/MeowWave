use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{
    login::{fresh_token, iso_time, local_peer, token_hash, AuthFailure, AuthState},
    now_ms,
    sealed_response::{open, seal},
    session::authenticate,
};

const MAX_TTL_SECONDS: i64 = 30 * 24 * 60 * 60;
const RETRY_WINDOW_MS: i64 = 60_000;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NewInvite {
    expires_in_seconds: i64,
    label: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Receipt {
    digest: Vec<u8>,
    retry_until: i64,
    sealed_response: Option<Vec<u8>>,
}

pub(super) async fn create_invite(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<NewInvite>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !(1..=MAX_TTL_SECONDS).contains(&input.expires_in_seconds)
        || input
            .label
            .as_ref()
            .is_some_and(|label| label.chars().count() > 128 || label.chars().any(char::is_control))
    {
        return Err(AuthFailure::Validation);
    }

    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut *transaction, &headers, now).await?;
    if session.user.role != "admin" || session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    let user_id = &session.user.id;
    let device_id = &session.device_id;
    let context = format!("{user_id}:{device_id}:{request_id}");
    let receipt: Option<Receipt> = sqlx::query_as(
        "SELECT digest, retry_until, sealed_response FROM invite_receipts
         WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(user_id)
    .bind(device_id)
    .bind(&request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some(receipt) = receipt {
        if receipt.digest.as_slice() != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        if receipt.retry_until <= now {
            return Err(AuthFailure::InviteAlreadyIssued);
        }
        let sealed = receipt
            .sealed_response
            .ok_or(AuthFailure::InviteAlreadyIssued)?;
        let body = open(&state.invite_cipher, &sealed, context.as_bytes())?;
        transaction.commit().await?;
        return Ok(created(body));
    }

    let invite_id = Uuid::new_v4().to_string();
    let token = fresh_token()?;
    let expires_at = now + input.expires_in_seconds * 1000;
    let body = json!({
        "invite": { "id": invite_id, "status": "active", "expires_at": iso_time(expires_at)? },
        "token": &*token,
    });
    let sealed = seal(&state.invite_cipher, &body, context.as_bytes())?;
    sqlx::query("INSERT INTO invites (id, token_hash, created_by, expires_at, label) VALUES (?, ?, ?, ?, ?)")
        .bind(&invite_id)
        .bind(token_hash(&token))
        .bind(user_id)
        .bind(expires_at)
        .bind(input.label)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("UPDATE invite_receipts SET sealed_response = NULL WHERE retry_until <= ? AND sealed_response IS NOT NULL")
        .bind(now)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "INSERT INTO invite_receipts (user_id, device_id, request_id, invite_id, digest, retry_until, sealed_response)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(user_id)
    .bind(device_id)
    .bind(&request_id)
    .bind(&invite_id)
    .bind(digest.as_slice())
    .bind((now + RETRY_WINDOW_MS).min(expires_at))
    .bind(sealed)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "INSERT INTO audit_log (id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
         VALUES (?, ?, 'create_invite', 'invite', ?, ?, 'success', ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(user_id)
    .bind(invite_id)
    .bind(request_id)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(created(body))
}

fn idempotency_key(headers: &HeaderMap) -> Option<Uuid> {
    let mut keys = headers.get_all("idempotency-key").iter();
    let key = keys.next()?.to_str().ok()?.parse().ok()?;
    keys.next().is_none().then_some(key)
}

fn created(body: Value) -> Response {
    (
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(body),
    )
        .into_response()
}
