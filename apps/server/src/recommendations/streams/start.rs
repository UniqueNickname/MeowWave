use super::wave::wave_batch;
use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};
use crate::recommendations::config::{SESSION_TTL_MS, WAVE_INITIAL};
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::models::{SeedKind, StreamCreate, StreamKind};
use crate::recommendations::radio::{find_station, open_station, snapshot};
use crate::recommendations::responses::{batch_json, batch_state, response, stream_json};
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
    if seed.is_none() && input.refresh_radio.is_some() {
        return Err(AuthFailure::Validation);
    }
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
    if let Some(mut body) = find_stream_receipt(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        None,
    )
    .await?
    {
        attach_radio_likes(&mut transaction, &account.user_id, &mut body).await?;
        transaction.commit().await?;
        return Ok(response(StatusCode::CREATED, body));
    }
    let seed = match seed {
        Some((SeedKind::Recording, id)) => Some((
            SeedKind::Recording,
            crate::catalog::resolve_track(&mut transaction, &id)
                .await?
                .ok_or(AuthFailure::TrackNotFound)?
                .id
                .to_string(),
        )),
        Some((SeedKind::Artist, id)) => {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM artists WHERE id=?)")
                    .bind(&id)
                    .fetch_one(&mut *transaction)
                    .await?;
            if !exists {
                return Err(AuthFailure::ArtistNotFound);
            }
            Some((SeedKind::Artist, id))
        }
        None => None,
    };
    let refresh = input.refresh_radio.unwrap_or(false);
    if refresh && account.role != "admin" {
        return Err(AuthFailure::Forbidden);
    }
    if let Some((seed_kind, seed_id)) = seed.as_ref().filter(|_| refresh_discovery) {
        let previous =
            existing_snapshot(&mut transaction, &account.user_id, *seed_kind, seed_id).await?;
        if refresh || previous.is_none() {
            // Retrieval uses existing, bounded metadata adapters only on a
            // missing snapshot or explicit refresh. Never per played track.
            transaction.commit().await?;
            if !matches!(
                tokio::time::timeout(
                    std::time::Duration::from_secs(8),
                    state.catalog.refresh_radio_discovery(
                        seed_id,
                        matches!(seed_kind, SeedKind::Recording),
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
            if let Some(mut body) = find_stream_receipt(
                &mut transaction,
                &account,
                &request_id,
                digest.as_slice(),
                None,
            )
            .await?
            {
                attach_radio_likes(&mut transaction, &account.user_id, &mut body).await?;
                transaction.commit().await?;
                return Ok(response(StatusCode::CREATED, body));
            }
        }
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let stream_id = Uuid::new_v4().to_string();
    let expires_at = now
        .checked_add(SESSION_TTL_MS)
        .ok_or(AuthFailure::Unavailable)?;
    let started = match seed {
        Some((kind, id)) => {
            build_radio(
                &mut transaction,
                &account,
                kind,
                &id,
                refresh,
                (&stream_id, expires_at, now),
            )
            .await?
        }
        None => {
            let items = wave_batch(
                &mut transaction,
                &account,
                WAVE_INITIAL,
                &HashSet::new(),
                now,
            )
            .await?;
            let evidence = crate::recommendations::generation::stream_evidence(
                &mut transaction,
                &account.user_id,
                &items,
            )
            .await?;
            let body = batch_json(
                &mut transaction,
                &stream_id,
                1,
                batch_state(items.len(), WAVE_INITIAL),
                expires_at,
                &items,
            )
            .await?;
            Started {
                kind: "wave",
                body,
                evidence,
                station: None,
                snapshot: None,
            }
        }
    };
    let issued: Vec<_> = started.body["items"]
        .as_array()
        .ok_or(AuthFailure::Unavailable)?
        .iter()
        .filter_map(|item| item["recording_id"].as_str())
        .collect();
    record_issuances(
        &mut transaction,
        &account.user_id,
        started.kind,
        &issued,
        now,
    )
    .await?;
    sqlx::query(
        "INSERT INTO recommendation_streams
           (id,user_id,device_id,station_id,kind,config_version,revision,issued,last_activity_at,
            expires_at,radio_snapshot_revision)
         VALUES (?,?,?,?,?,?,1,?,?,?,?)",
    )
    .bind(&stream_id)
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&started.station)
    .bind(started.kind)
    .bind(CONFIG_VERSION)
    .bind(serde_json::to_string(&issued).map_err(|_| AuthFailure::Unavailable)?)
    .bind(now)
    .bind(expires_at)
    .bind(started.snapshot)
    .execute(&mut *transaction)
    .await?;
    let Started {
        mut body, evidence, ..
    } = started;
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
    attach_radio_likes(&mut transaction, &account.user_id, &mut body).await?;
    transaction.commit().await?;
    Ok(response(StatusCode::CREATED, body))
}

async fn attach_radio_likes(
    db: &mut sqlx::SqliteConnection,
    owner: &str,
    body: &mut serde_json::Value,
) -> Result<(), AuthFailure> {
    if body["snapshot_revision"].as_i64().is_none_or(|rev| rev < 1) {
        return Ok(());
    }
    let ids: Vec<_> = body["items"]
        .as_array()
        .into_iter()
        .flatten()
        .take(50)
        .filter_map(|item| item["recording_id"].as_str())
        .collect();
    let rows: Vec<(String, i64, bool, i64, Option<i64>)> = sqlx::query_as(
        "SELECT j.value, r.revision, coalesce(l.active,0), coalesce(l.version,0), l.changed_at
         FROM json_each(?) j JOIN recordings r ON r.id=j.value AND r.merged_to IS NULL
         LEFT JOIN likes l ON l.user_id=? AND l.entity_id=j.value",
    )
    .bind(serde_json::to_string(&ids).map_err(|_| AuthFailure::Unavailable)?)
    .bind(owner)
    .fetch_all(db)
    .await?;
    body["radio_likes"] = serde_json::Value::Object(rows.into_iter().map(|(id, recording_revision, active, version, changed_at)| {
        let date = changed_at.and_then(|date| crate::auth::iso_time(date).ok());
        (id, serde_json::json!({"active":active,"version":version,"changed_at":date,"recording_revision":recording_revision}))
    }).collect());
    Ok(())
}

struct Started {
    kind: &'static str,
    body: serde_json::Value,
    evidence: serde_json::Value,
    station: Option<String>,
    snapshot: Option<i64>,
}

async fn existing_snapshot(
    db: &mut sqlx::SqliteConnection,
    user: &str,
    kind: SeedKind,
    id: &str,
) -> Result<Option<snapshot::Snapshot>, AuthFailure> {
    match find_station(db, user, kind, id).await? {
        Some(station) => snapshot::latest(db, &station).await,
        None => Ok(None),
    }
}

async fn build_radio(
    db: &mut sqlx::SqliteConnection,
    account: &crate::auth::ActiveAccount,
    kind: SeedKind,
    id: &str,
    refresh: bool,
    times: (&str, i64, i64),
) -> Result<Started, AuthFailure> {
    let (stream, expires_at, now) = times;
    use crate::recommendations::radio::lifecycle::{Policy, RETRY_MS};
    let policy = Policy::read(db, kind).await?;
    let station = find_station(db, &account.user_id, kind, id).await?;
    let (previous, cooldown) = if let Some(station) = &station {
        let retry_at: Option<i64> =
            sqlx::query_scalar("SELECT snapshot_retry_at FROM radio_stations WHERE id=?")
                .bind(station)
                .fetch_one(&mut *db)
                .await?;
        (
            snapshot::latest(db, station).await?,
            retry_at.is_some_and(|at| at > now),
        )
    } else {
        (None, false)
    };
    let due = policy.due(previous.as_ref(), now)?;
    let mut backed_off = false;
    let selected = if refresh || previous.is_none() || (due && !cooldown) {
        let had_snapshot = previous.is_some();
        match snapshot::prepare(db, &account.user_id, kind, id, now, true).await {
            Ok((mut proposed, _)) => {
                proposed.set_refresh_reason(if refresh {
                    "manual"
                } else if had_snapshot {
                    "lazy_due"
                } else {
                    "first_open"
                })?;
                if proposed.catalog_still_current().await? {
                    backed_off = !proposed.has_tracks();
                    match previous {
                        Some(previous) if backed_off => previous,
                        previous => snapshot::retain_previous(previous, proposed),
                    }
                } else if let Some(previous) = previous {
                    backed_off = true;
                    previous
                } else {
                    // A new station may fall back without pinning optional data.
                    let (mut fallback, _) =
                        snapshot::prepare(db, &account.user_id, kind, id, now, false).await?;
                    fallback.set_refresh_reason("first_open")?;
                    backed_off = !fallback.has_tracks();
                    fallback
                }
            }
            Err(_) if !refresh && had_snapshot => {
                backed_off = true;
                previous.ok_or(AuthFailure::Unavailable)?
            }
            Err(error) => return Err(error),
        }
    } else {
        previous.ok_or(AuthFailure::Unavailable)?
    };
    let station = open_station(db, account, kind, id, now).await?;
    let selected = if selected.revision == 0 {
        selected.publish(db, &station, now).await?
    } else {
        selected
    };
    if backed_off {
        sqlx::query("UPDATE radio_stations SET snapshot_retry_at=? WHERE id=?")
            .bind(now + RETRY_MS)
            .bind(&station)
            .execute(&mut *db)
            .await?;
    }
    let items = selected.rendered(db).await?;
    let next_due = policy.due_at(selected.generated_at)?;
    let evidence = selected.evidence()?;
    let wanted = usize::try_from(selected.target_size).map_err(|_| AuthFailure::Unavailable)?;
    let mut body = stream_json(
        stream,
        1,
        batch_state(items.len(), wanted),
        expires_at,
        items,
    )?;
    body["station_id"] = serde_json::json!(station);
    body["snapshot_revision"] = serde_json::json!(selected.revision);
    body["target_size"] = serde_json::json!(selected.target_size);
    body["snapshot_updated_at"] = serde_json::json!(crate::auth::iso_time(selected.generated_at)?);
    body["snapshot_next_due_at"] = serde_json::json!(crate::auth::iso_time(next_due)?);
    body["snapshot_refresh_reason"] = evidence["refresh_reason"]
        .as_str()
        .unwrap_or("legacy")
        .into();
    body["snapshot_stale"] =
        serde_json::json!(!selected.has_tracks() || backed_off || next_due <= now);
    Ok(Started {
        kind: "radio",
        body,
        evidence,
        station: Some(station),
        snapshot: Some(selected.revision),
    })
}
