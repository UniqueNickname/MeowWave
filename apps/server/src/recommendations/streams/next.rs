use super::wave::wave_batch;
use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};
use crate::recommendations::config::SESSION_TTL_MS;
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::models::StreamNext;
use crate::recommendations::responses::{batch_json, batch_state, response};
use crate::recommendations::snapshot_retry::retry_snapshot;
use crate::recommendations::streams::receipts::{find_stream_receipt, persist_batch};
use crate::recommendations::Recommendations;
use axum::extract::rejection::JsonRejection;
use axum::extract::rejection::PathRejection;
use axum::extract::ConnectInfo;
use axum::extract::Json;
use axum::extract::Path;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::Response;
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::sync::Arc;
use uuid::Uuid;

#[derive(sqlx::FromRow)]
struct StreamRow {
    station_id: Option<String>,
    kind: String,
    revision: i64,
    issued: String,
    expires_at: i64,
    radio_snapshot_revision: Option<i64>,
}

pub(crate) async fn next_batch(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<StreamNext>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(stream_id) = path.map_err(|_| AuthFailure::Validation)?;
    let stream_id = stream_id.to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !(1..=10).contains(&input.count) {
        return Err(AuthFailure::Validation);
    }
    retry_snapshot(|_| next_attempt(&state, &headers, &stream_id, &input)).await
}

async fn next_attempt(
    state: &Recommendations,
    headers: &HeaderMap,
    stream_id: &str,
    input: &StreamNext,
) -> Result<Response, AuthFailure> {
    let request_id = idempotency_key(headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let digest = Sha256::digest(serde_json::to_vec(input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = state.database.begin().await?;
    let account = require_active(&mut *transaction, headers).await?;
    if let Some(body) = find_stream_receipt(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        Some(stream_id),
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(response(StatusCode::OK, body));
    }
    let stream: Option<StreamRow> = sqlx::query_as(
        "SELECT station_id,kind,revision,issued,expires_at,radio_snapshot_revision FROM recommendation_streams
         WHERE id = ? AND user_id = ? AND device_id = ?",
    )
    .bind(stream_id)
    .bind(&account.user_id)
    .bind(&account.device_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(StreamRow {
        station_id,
        kind,
        revision,
        issued: saved_history,
        expires_at,
        radio_snapshot_revision,
    }) = stream
    else {
        return Err(AuthFailure::RecommendationStreamNotFound);
    };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if expires_at < now {
        sqlx::query("DELETE FROM recommendation_streams WHERE id = ?")
            .bind(stream_id)
            .execute(&mut *transaction)
            .await?;
        return Err(AuthFailure::RecommendationStreamNotFound);
    }
    if input.expected_revision != revision {
        return Err(AuthFailure::SyncConflict);
    }
    let mut issued: Vec<String> =
        serde_json::from_str(&saved_history).map_err(|_| AuthFailure::Unavailable)?;
    let wanted = usize::from(input.count);
    let (items, evidence) = if kind == "radio" {
        // Old clients can still ask for a next batch, but a fixed radio has
        // already delivered its entire queue. Keep existing issued history.
        (Vec::new(), serde_json::json!({"kind":"fixed_radio_end"}))
    } else {
        let items = wave_batch(&mut transaction, &account, wanted, stream_id, &issued, now).await?;
        let evidence = crate::recommendations::generation::stream_evidence(
            &mut transaction,
            &account.user_id,
            &items,
        )
        .await?;
        (items, evidence)
    };
    record_issuances(
        &mut transaction,
        &account.user_id,
        &kind,
        &items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        now,
    )
    .await?;
    let revision = revision.checked_add(1).ok_or(AuthFailure::Unavailable)?;
    let expires_at = now
        .checked_add(SESSION_TTL_MS)
        .ok_or(AuthFailure::Unavailable)?;
    issued.extend(items.iter().map(|item| item.id.clone()));
    let issued_json = if kind == "radio" {
        saved_history
    } else {
        serde_json::to_string(&issued).map_err(|_| AuthFailure::Unavailable)?
    };
    let mut body = batch_json(
        &mut transaction,
        stream_id,
        revision,
        batch_state(items.len(), wanted),
        expires_at,
        &items,
    )
    .await?;
    if let Some(station_id) = station_id {
        body["station_id"] = serde_json::json!(station_id);
    }
    if let Some(snapshot) = radio_snapshot_revision {
        body["snapshot_revision"] = serde_json::json!(snapshot);
    }
    let updated = sqlx::query(
        "UPDATE recommendation_streams
         SET revision = ?, issued = ?, last_activity_at = ?, expires_at = ?
         WHERE id = ? AND revision = ?",
    )
    .bind(revision)
    .bind(&issued_json)
    .bind(now)
    .bind(expires_at)
    .bind(stream_id)
    .bind(input.expected_revision)
    .execute(&mut *transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    persist_batch(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        stream_id,
        revision,
        &body,
        &evidence,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::OK, body))
}
