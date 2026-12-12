use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, RADIO_FAMILIAR_PCT, RADIO_HEARD_MS, RADIO_HEARD_RELAX_MS,
    SESSION_TTL_MS, WAVE_COOLDOWN_DAYS, WAVE_COOLDOWN_RELAX_DAYS, WAVE_FAMILIAR_PCT,
};
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::models::StreamNext;
use crate::recommendations::pipeline;
use crate::recommendations::responses::{batch_json, batch_state, response};
use crate::recommendations::selection::{familiar_quota, interleave, score_map};
use crate::recommendations::streams::receipts::{find_stream_receipt, persist_batch};
use crate::recommendations::Recommendations;
use crate::recommendations::{Boost, Candidate};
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
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    if let Some(body) = find_stream_receipt(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        Some(&stream_id),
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
    .bind(&stream_id)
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
            .bind(&stream_id)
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
    let pool = pipeline::build_pool(
        &mut transaction,
        &account.user_id,
        Some(&account.device_id),
        now,
    )
    .await?;
    let (boost, seed_id) = match (kind.as_str(), station_id.as_deref()) {
        ("radio", Some(station_id)) => {
            let (seed_kind, seed_id): (String, String) =
                sqlx::query_as("SELECT seed_kind, seed_id FROM radio_stations WHERE id = ?")
                    .bind(station_id)
                    .fetch_one(&mut *transaction)
                    .await?;
            (
                pool.seed_boost(Some((seed_kind.as_str(), seed_id.as_str())), now),
                Some(seed_id),
            )
        }
        _ => (Boost::default(), None),
    };
    let slot = seed_id.as_deref().unwrap_or("wave");
    let scores = score_map(&pool, &pool.candidates, &account.user_id, slot, now, boost);
    let unseen: Vec<Candidate> = pool
        .candidates
        .iter()
        .filter(|c| !issued.contains(&c.id))
        .cloned()
        .collect();
    // Мягкое окно прошлых выдач между сессиями; канон сессии остаётся жёстким.
    let unseen = if station_id.is_some() {
        let heard =
            pipeline::recently_heard(&mut transaction, &account.user_id, RADIO_HEARD_MS, now)
                .await?;
        let relaxed = pipeline::recently_heard(
            &mut transaction,
            &account.user_id,
            RADIO_HEARD_RELAX_MS,
            now,
        )
        .await?;
        pipeline::soft_candidates(&unseen, &heard, &relaxed, wanted)
    } else {
        let cooldown = pipeline::recent_issuances(
            &mut transaction,
            &account.user_id,
            "wave",
            WAVE_COOLDOWN_DAYS,
            now,
        )
        .await?;
        let relaxed = pipeline::recent_issuances(
            &mut transaction,
            &account.user_id,
            "wave",
            WAVE_COOLDOWN_RELAX_DAYS,
            now,
        )
        .await?;
        pipeline::soft_candidates(&unseen, &cooldown, &relaxed, wanted)
    };
    // Стартовая доля знакомых по ADR-15: радио 30/70, волна 50/50; пустой сегмент
    // заполняется другим.
    let familiar_pct = if station_id.is_some() {
        RADIO_FAMILIAR_PCT
    } else {
        WAVE_FAMILIAR_PCT
    };
    let (known, fresh): (Vec<Candidate>, Vec<Candidate>) =
        unseen.into_iter().partition(|candidate| candidate.familiar);
    let known_picked = pipeline::diversify(
        known,
        &scores,
        familiar_quota(wanted, familiar_pct),
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        seed_id.as_deref(),
        &pool,
    );
    let picked: HashSet<&str> = known_picked.iter().map(|c| c.id.as_str()).collect();
    let fresh_picked = pipeline::diversify_after(
        fresh
            .into_iter()
            .filter(|c| !picked.contains(c.id.as_str()))
            .collect(),
        &scores,
        wanted - known_picked.len(),
        pipeline::Limits {
            artist: PER_ARTIST,
            release: PER_RELEASE,
            work: PER_WORK,
        },
        seed_id.as_deref(),
        &pool,
        &known_picked,
    );
    let items = interleave(known_picked, fresh_picked, 100 - familiar_pct);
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
    let body = batch_json(
        &stream_id,
        revision,
        batch_state(items.len(), wanted),
        expires_at,
        &items,
    )?;
    sqlx::query(
        "UPDATE recommendation_streams
         SET revision = ?, issued = ?, last_activity_at = ?, expires_at = ? WHERE id = ?",
    )
    .bind(revision)
    .bind(&issued_json)
    .bind(now)
    .bind(expires_at)
    .bind(&stream_id)
    .execute(&mut *transaction)
    .await?;
    persist_batch(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        &stream_id,
        revision,
        &body,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::OK, body))
}
