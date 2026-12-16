use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::auth::{open_sealed as open, seal, AuthFailure};

// Temporary credentials stay replayable by the same Idempotency-Key for a
// limited window; afterwards the sealed response is destroyed and the receipt
// only reports that the issuance already happened.
const CREDENTIAL_WINDOW_MS: i64 = 60_000;

#[derive(sqlx::FromRow)]
struct Receipt {
    digest: Vec<u8>,
    sealed_response: Option<Vec<u8>>,
    status_code: i64,
}

pub(crate) fn digest_of(action: &str, target: &str, body: &Value) -> Result<Vec<u8>, AuthFailure> {
    let canonical = serde_json::to_vec(&json!(
        { "action": action, "target": target, "body": body }
    ))
    .map_err(|_| AuthFailure::Unavailable)?;
    Ok(Sha256::digest(canonical).to_vec())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn replay_guard(
    cipher: &XChaCha20Poly1305,
    transaction: &mut Transaction<'_, Sqlite>,
    actor: &str,
    device: &str,
    request_id: &str,
    action: &str,
    target: &str,
    body: &Value,
    now: i64,
) -> Result<Option<(StatusCode, Option<Value>)>, AuthFailure> {
    sqlx::query(
        "UPDATE admin_action_receipts SET sealed_response = NULL
         WHERE action IN ('create', 'reset', 'storage_pairing_create') AND sealed_response IS NOT NULL AND created_at <= ?",
    )
    .bind(now - CREDENTIAL_WINDOW_MS)
    .execute(&mut **transaction)
    .await?;
    let digest = digest_of(action, target, body)?;
    let receipt: Option<Receipt> = sqlx::query_as(
        "SELECT digest, sealed_response, status_code FROM admin_action_receipts
         WHERE actor_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(actor)
    .bind(device)
    .bind(request_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(receipt) = receipt else {
        return Ok(None);
    };
    if receipt.digest != digest {
        return Err(AuthFailure::Conflict);
    }
    let status = StatusCode::from_u16(
        u16::try_from(receipt.status_code).map_err(|_| AuthFailure::Unavailable)?,
    )
    .map_err(|_| AuthFailure::Unavailable)?;
    let Some(sealed) = receipt.sealed_response else {
        return Err(
            if matches!(action, "create" | "reset" | "storage_pairing_create") {
                AuthFailure::CredentialsIssued
            } else {
                // A deleted target's receipt retains its digest but no personal response.
                AuthFailure::Conflict
            },
        );
    };
    let context = format!("{actor}:{device}:{request_id}");
    let value = open(cipher, &sealed, context.as_bytes())?;
    Ok(Some((status, Some(value))))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn save_receipt(
    cipher: &XChaCha20Poly1305,
    transaction: &mut Transaction<'_, Sqlite>,
    actor: &str,
    device: &str,
    request_id: &str,
    action: &str,
    target: &str,
    digest: &[u8],
    body: &Value,
    status: StatusCode,
    now: i64,
) -> Result<(), AuthFailure> {
    let context = format!("{actor}:{device}:{request_id}");
    let sealed = seal(cipher, body, context.as_bytes())?;
    sqlx::query(
        "INSERT INTO admin_action_receipts
         (actor_id, device_id, request_id, action, target_id, digest, sealed_response, status_code, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(actor)
    .bind(device)
    .bind(request_id)
    .bind(action)
    .bind(target)
    .bind(digest)
    .bind(sealed)
    .bind(i64::from(status.as_u16()))
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

pub(crate) async fn audit(
    transaction: &mut Transaction<'_, Sqlite>,
    actor: &str,
    action: &str,
    target_kind: &str,
    target: &str,
    request_id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO audit_log (id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 'success', ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(actor)
    .bind(action)
    .bind(target_kind)
    .bind(target)
    .bind(request_id)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

pub(crate) fn respond(status: StatusCode, body: Option<Value>) -> Response {
    match body {
        Some(body) => (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response(),
        None => (status, [(header::CACHE_CONTROL, "no-store")]).into_response(),
    }
}

pub(crate) async fn decode_cursor(
    cipher: &XChaCha20Poly1305,
    cursor: Option<String>,
    context: &[u8],
) -> Result<Value, AuthFailure> {
    match cursor {
        None => Ok(Value::Null),
        Some(cursor) if cursor.len() <= 4096 => {
            let bytes = URL_SAFE_NO_PAD
                .decode(cursor)
                .map_err(|_| AuthFailure::Validation)?;
            open(cipher, &bytes, context).map_err(|_| AuthFailure::Validation)
        }
        Some(_) => Err(AuthFailure::Validation),
    }
}
