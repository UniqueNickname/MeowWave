use super::wave::wave_batch;
use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};
use crate::recommendations::config::SESSION_TTL_MS;
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::models::{SeedKind, StreamNext};
use crate::recommendations::radio::{radio_batch, RadioBatch};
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
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use uuid::Uuid;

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
    let stream: Option<(Option<String>, String, i64, String, i64)> = sqlx::query_as(
        "SELECT station_id, kind, revision, issued, expires_at FROM recommendation_streams
         WHERE id = ? AND user_id = ? AND device_id = ?",
    )
    .bind(stream_id)
    .bind(&account.user_id)
    .bind(&account.device_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some((station_id, kind, revision, issued, expires_at)) = stream else {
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
    let mut issued: HashSet<String> =
        serde_json::from_str(&issued).map_err(|_| AuthFailure::Unavailable)?;
    let wanted = usize::from(input.count);
    let items = if let Some(station_id) = &station_id {
        let (seed_kind, seed_id): (String, String) =
            sqlx::query_as("SELECT seed_kind, seed_id FROM radio_stations WHERE id = ?")
                .bind(station_id)
                .fetch_one(&mut *transaction)
                .await?;
        let kind = SeedKind::from_storage(&seed_kind);
        let seed_id = match kind {
            SeedKind::Artist => seed_id,
            SeedKind::Recording => crate::catalog::resolve_track(&mut transaction, &seed_id)
                .await?
                .ok_or(AuthFailure::TrackNotFound)?
                .id
                .to_string(),
        };
        radio_batch(
            &mut transaction,
            RadioBatch {
                user: &account.user_id,
                device: Some(&account.device_id),
                kind,
                seed: &seed_id,
                seen: &issued,
                opening: false,
                limit: wanted,
                now,
            },
        )
        .await?
    } else {
        wave_batch(&mut transaction, &account, wanted, &issued, now).await?
    };
    let evidence = crate::recommendations::generation::stream_evidence(
        &mut transaction,
        &account.user_id,
        &items,
    )
    .await?;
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
    let issued_json = {
        let mut ordered: Vec<&String> = issued.iter().collect();
        ordered.sort();
        serde_json::to_string(&ordered).map_err(|_| AuthFailure::Unavailable)?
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
    sqlx::query(
        "UPDATE recommendation_streams
         SET revision = ?, issued = ?, last_activity_at = ?, expires_at = ? WHERE id = ?",
    )
    .bind(revision)
    .bind(&issued_json)
    .bind(now)
    .bind(expires_at)
    .bind(stream_id)
    .execute(&mut *transaction)
    .await?;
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
