use super::wave::wave_batch;
use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};
use crate::recommendations::config::{RADIO_START, SESSION_TTL_MS, WAVE_INITIAL};
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::models::{SeedKind, StreamCreate, StreamKind};
use crate::recommendations::radio::{open_station, radio_batch, RadioBatch};
use crate::recommendations::responses::{batch_json, batch_state, response};
use crate::recommendations::snapshot_retry::retry_snapshot;
use crate::recommendations::streams::receipts::{find_stream_receipt, persist_batch};
use crate::recommendations::Recommendations;
use crate::recommendations::CONFIG_VERSION;
use axum::extract::rejection::JsonRejection;
use axum::extract::ConnectInfo;
use axum::extract::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::Response;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) async fn start_stream(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    input: Result<Json<StreamCreate>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    retry_snapshot(|first| start_attempt(&state, &headers, &input, first)).await
}

async fn start_attempt(
    state: &Recommendations,
    headers: &HeaderMap,
    input: &StreamCreate,
    refresh_discovery: bool,
) -> Result<Response, AuthFailure> {
    let seed = match (input.kind, input.seed_kind, input.seed_id) {
        (StreamKind::Radio, Some(kind), Some(id)) => Some((kind, id.to_string())),
        (StreamKind::Wave, None, None) => None,
        _ => return Err(AuthFailure::Validation),
    };
    let has_hint = input.seed_discovery_id.is_some() || input.seed_artist.is_some();
    if (has_hint && !matches!(seed, Some((SeedKind::Recording, _))))
        || input.seed_discovery_id.as_ref().is_some_and(|id| {
            !(1..=20).contains(&id.len())
                || id.starts_with('0')
                || !id.bytes().all(|byte| byte.is_ascii_digit())
        })
        || input.seed_artist.as_ref().is_some_and(|name| {
            name.trim().is_empty()
                || name.chars().count() > 128
                || name.chars().any(char::is_control)
        })
    {
        return Err(AuthFailure::Validation);
    }
    let request_id = idempotency_key(headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let digest = Sha256::digest(serde_json::to_vec(input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = state.database.begin().await?;
    let mut account = require_active(&mut *transaction, headers).await?;
    if let Some(body) = find_stream_receipt(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        None,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(response(StatusCode::CREATED, body));
    }
    if let Some((seed_kind, seed_id)) = seed.as_ref().filter(|_| refresh_discovery) {
        let recording = matches!(seed_kind, SeedKind::Recording);
        let canonical = if recording {
            crate::catalog::resolve_track(&mut transaction, seed_id)
                .await?
                .ok_or(AuthFailure::TrackNotFound)?
                .id
                .to_string()
        } else {
            seed_id.clone()
        };
        // Do not hold SQLite's writer lock during external discovery. A provider
        // outage must not prevent playback from the existing catalog.
        transaction.commit().await?;
        if !matches!(
            tokio::time::timeout(
                std::time::Duration::from_secs(8),
                state.catalog.refresh_radio_discovery(
                    &canonical,
                    recording,
                    input.seed_discovery_id.as_deref(),
                    input.seed_artist.as_deref(),
                    &account.user_id,
                ),
            )
            .await,
            Ok(Ok(()))
        ) {
            eprintln!("Radio discovery unavailable; using cached candidates");
        }
        transaction = state.database.begin().await?;
        account = require_active(&mut *transaction, headers).await?;
        if let Some(body) = find_stream_receipt(
            &mut transaction,
            &account,
            &request_id,
            digest.as_slice(),
            None,
        )
        .await?
        {
            transaction.commit().await?;
            return Ok(response(StatusCode::CREATED, body));
        }
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seen = HashSet::new();
    let (station_seed, items, wanted, kind) = match seed {
        Some((seed_kind, seed_id)) => {
            let seed_id = match seed_kind {
                SeedKind::Artist => seed_id,
                SeedKind::Recording => crate::catalog::resolve_track(&mut transaction, &seed_id)
                    .await?
                    .ok_or(AuthFailure::TrackNotFound)?
                    .id
                    .to_string(),
            };
            let items = radio_batch(
                &mut transaction,
                RadioBatch {
                    user: &account.user_id,
                    device: Some(&account.device_id),
                    kind: seed_kind,
                    seed: &seed_id,
                    seen: &seen,
                    opening: true,
                    limit: RADIO_START,
                    now,
                },
            )
            .await?;
            (Some((seed_kind, seed_id)), items, RADIO_START, "radio")
        }
        None => {
            let items = wave_batch(&mut transaction, &account, WAVE_INITIAL, &seen, now).await?;
            (None, items, WAVE_INITIAL, "wave")
        }
    };
    let evidence = crate::recommendations::generation::stream_evidence(
        &mut transaction,
        &account.user_id,
        &items,
    )
    .await?;
    // The station upsert is still the first write, after all retrieval.
    let station_id = if let Some((seed_kind, seed_id)) = station_seed {
        Some(open_station(&mut transaction, &account, seed_kind, &seed_id, now).await?)
    } else {
        None
    };
    record_issuances(
        &mut transaction,
        &account.user_id,
        kind,
        &items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        now,
    )
    .await?;
    let stream_id = Uuid::new_v4().to_string();
    let expires_at = now
        .checked_add(SESSION_TTL_MS)
        .ok_or(AuthFailure::Unavailable)?;
    let issued: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
    sqlx::query(
        "INSERT INTO recommendation_streams
           (id, user_id, device_id, station_id, kind, config_version, revision, issued, last_activity_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?, ?)",
    )
    .bind(&stream_id)
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&station_id)
    .bind(kind)
    .bind(CONFIG_VERSION)
    .bind(serde_json::to_string(&issued).map_err(|_| AuthFailure::Unavailable)?)
    .bind(now)
    .bind(expires_at)
    .execute(&mut *transaction)
    .await?;
    if let Some(station_id) = &station_id {
        // Карусель станции — снимок выбранных при запуске записей.
        sqlx::query("DELETE FROM radio_station_items WHERE station_id = ?")
            .bind(station_id)
            .execute(&mut *transaction)
            .await?;
        for (position, item) in items.iter().enumerate() {
            sqlx::query(
                "INSERT INTO radio_station_items (station_id, position, recording_id) VALUES (?, ?, ?)",
            )
            .bind(station_id)
            .bind(i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?)
            .bind(&item.id)
            .execute(&mut *transaction)
            .await?;
        }
        sqlx::query("UPDATE radio_stations SET carousel_updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(station_id)
            .execute(&mut *transaction)
            .await?;
    }
    let mut body = batch_json(
        &mut transaction,
        &stream_id,
        1,
        batch_state(items.len(), wanted),
        expires_at,
        &items,
    )
    .await?;
    if let Some(station_id) = station_id {
        body["station_id"] = serde_json::json!(station_id);
    }
    persist_batch(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        &stream_id,
        1,
        &body,
        &evidence,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::CREATED, body))
}
