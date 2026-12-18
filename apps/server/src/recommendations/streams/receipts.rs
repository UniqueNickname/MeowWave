// Повтор с тем же Idempotency-Key возвращает сохранённый батч; то же ключ с
// другим телом или чужим потоком — IDEMPOTENCY_MISMATCH.

use crate::auth::{ActiveAccount, AuthFailure};
use serde_json::Value;
use sqlx::SqliteConnection;

pub(crate) async fn find_stream_receipt(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    request_id: &str,
    digest: &[u8],
    stream_id: Option<&str>,
) -> Result<Option<Value>, AuthFailure> {
    let receipt: Option<(Vec<u8>, String, i64)> = sqlx::query_as(
        "SELECT digest, stream_id, revision FROM recommendation_stream_receipts
         WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some((saved, bound_stream, revision)) = receipt else {
        return Ok(None);
    };
    if saved != digest || stream_id.is_some_and(|stream| bound_stream != stream) {
        return Err(AuthFailure::Conflict);
    }
    let stored: Option<String> = sqlx::query_scalar(
        "SELECT response FROM recommendation_stream_batches WHERE stream_id = ? AND revision = ?",
    )
    .bind(&bound_stream)
    .bind(revision)
    .fetch_optional(&mut *transaction)
    .await?;
    stored
        .map(|text| serde_json::from_str(&text).map_err(|_| AuthFailure::Unavailable))
        .transpose()
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn persist_batch(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    request_id: &str,
    digest: &[u8],
    stream_id: &str,
    revision: i64,
    body: &Value,
    evidence: &Value,
    now: i64,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO recommendation_stream_batches (stream_id, revision, response, created_at, generation_evidence)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(stream_id)
    .bind(revision)
    .bind(body.to_string())
    .bind(now)
    .bind(evidence.to_string())
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "INSERT INTO recommendation_stream_receipts (user_id, device_id, request_id, digest, stream_id, revision)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(request_id)
    .bind(digest)
    .bind(stream_id)
    .bind(revision)
    .execute(&mut *transaction)
    .await?;
    Ok(())
}
