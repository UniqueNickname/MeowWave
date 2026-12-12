use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, RADIO_FAMILIAR_PCT, RADIO_HEARD_MS, RADIO_HEARD_RELAX_MS,
    RADIO_START, SESSION_TTL_MS, WAVE_COOLDOWN_DAYS, WAVE_COOLDOWN_RELAX_DAYS, WAVE_FAMILIAR_PCT,
    WAVE_INITIAL,
};
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::models::{SeedKind, StreamCreate, StreamKind};
use crate::recommendations::pipeline;
use crate::recommendations::radio::open_station;
use crate::recommendations::responses::{batch_json, batch_state, response};
use crate::recommendations::selection::{familiar_quota, interleave, score_map};
use crate::recommendations::streams::receipts::{find_stream_receipt, persist_batch};
use crate::recommendations::Recommendations;
use crate::recommendations::{Boost, Candidate, CONFIG_VERSION};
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
    let seed = match (input.kind, input.seed_kind, input.seed_id) {
        (StreamKind::Radio, Some(kind), Some(id)) => Some((kind, id.to_string())),
        (StreamKind::Wave, None, None) => None,
        _ => return Err(AuthFailure::Validation),
    };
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
        None,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(response(StatusCode::CREATED, body));
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let station_id = match &seed {
        Some((seed_kind, seed_id)) => {
            Some(open_station(&mut transaction, &account, *seed_kind, seed_id, now).await?)
        }
        None => None,
    };
    let kind = if station_id.is_some() {
        "radio"
    } else {
        "wave"
    };
    let pool = pipeline::build_pool(
        &mut transaction,
        &account.user_id,
        Some(&account.device_id),
        now,
    )
    .await?;
    let boost = match &seed {
        Some((seed_kind, seed_id)) => {
            pool.seed_boost(Some((seed_kind.as_str(), seed_id.as_str())), now)
        }
        None => Boost::default(),
    };
    let slot = station_id.as_deref().unwrap_or("wave");
    let wanted = if station_id.is_some() {
        RADIO_START
    } else {
        WAVE_INITIAL
    };
    let scores = score_map(&pool, &pool.candidates, &account.user_id, slot, now, boost);
    // Мягкое окно прошлых выдач: волна исключает выдачи за 7 суток, радио —
    // квалифицированно слушавшиеся за 72 часа; при нехватке окно сужается.
    let eligible = if station_id.is_some() {
        // Явно выбранное семя-запись не подпадает под окно прослушивания (RADIO.md).
        let mut heard =
            pipeline::recently_heard(&mut transaction, &account.user_id, RADIO_HEARD_MS, now)
                .await?;
        let mut relaxed = pipeline::recently_heard(
            &mut transaction,
            &account.user_id,
            RADIO_HEARD_RELAX_MS,
            now,
        )
        .await?;
        if let Some((SeedKind::Recording, seed_id)) = seed.as_ref() {
            heard.remove(seed_id.as_str());
            relaxed.remove(seed_id.as_str());
        }
        pipeline::soft_candidates(&pool.candidates, &heard, &relaxed, wanted)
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
        pipeline::soft_candidates(&pool.candidates, &cooldown, &relaxed, wanted)
    };
    let mut items: Vec<Candidate> = Vec::new();
    if let Some((SeedKind::Recording, seed_id)) = seed.as_ref() {
        // Семенная запись открывает карусель, если доступна на устройстве.
        if let Some(candidate) = eligible.iter().find(|c| c.id == *seed_id) {
            items.push(candidate.clone());
        }
    }
    let used: HashSet<String> = items.iter().map(|c| c.id.clone()).collect();
    let rest: Vec<Candidate> = eligible
        .iter()
        .filter(|c| !used.contains(&c.id))
        .cloned()
        .collect();
    let seed_ref = seed.as_ref().map(|(_, id)| id.as_str());
    // Стартовая доля знакомых по ADR-15: радио 30/70, волна 50/50. Семенная запись
    // открывает карусель и учитывается как знакомая; квота распределяется на остаток.
    let familiar_pct = if station_id.is_some() {
        RADIO_FAMILIAR_PCT
    } else {
        WAVE_FAMILIAR_PCT
    };
    let wanted_rest = wanted - items.len();
    let (known, fresh): (Vec<Candidate>, Vec<Candidate>) =
        rest.into_iter().partition(|candidate| candidate.familiar);
    let known_picked = pipeline::diversify(
        known,
        &scores,
        familiar_quota(wanted_rest, familiar_pct),
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        seed_ref,
        &pool,
    );
    let picked: HashSet<&str> = known_picked.iter().map(|c| c.id.as_str()).collect();
    let previous: Vec<_> = items.iter().chain(&known_picked).cloned().collect();
    let fresh_picked = pipeline::diversify_after(
        fresh
            .into_iter()
            .filter(|c| !picked.contains(c.id.as_str()))
            .collect(),
        &scores,
        wanted_rest - known_picked.len(),
        pipeline::Limits {
            artist: PER_ARTIST,
            release: PER_RELEASE,
            work: PER_WORK,
        },
        seed_ref,
        &pool,
        &previous,
    );
    items.extend(interleave(known_picked, fresh_picked, 100 - familiar_pct));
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
    let body = batch_json(
        &stream_id,
        1,
        batch_state(items.len(), wanted),
        expires_at,
        &items,
    )?;
    persist_batch(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        &stream_id,
        1,
        &body,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::CREATED, body))
}
