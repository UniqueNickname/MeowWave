//! The admin endpoint changes policy only. It never queues a generation.
use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde_json::{json, Value};
use sqlx::{SqliteConnection, SqlitePool};

use super::AdminState;
use crate::{
    auth::{idempotency_key, local_peer, now_ms, require_admin, AuthFailure},
    operations::{audit, digest_of, replay_guard, respond, save_receipt},
};

mod model;
use model::{Change, Config};

pub(super) async fn get(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let mut overview = model::overview(&mut tx, now_ms().ok_or(AuthFailure::Unavailable)?).await?;
    tx.commit().await?;
    overview["channels"] = channels(&state.database).await?;
    Ok(respond(StatusCode::OK, Some(overview)))
}

pub(super) async fn put(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<Change>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let request = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(change) = input.map_err(|_| AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let body = serde_json::to_value(&change).map_err(|_| AuthFailure::Unavailable)?;
    let (version, config, reset) = change.into_config()?;
    let action = "recommendation_settings";
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        action,
        "global",
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let next = update(&mut tx, version, config, now, reset).await?;
    audit(
        &mut tx,
        &actor,
        if reset {
            "reset_recommendation_settings"
        } else {
            "update_recommendation_settings"
        },
        action,
        "global",
        &request,
        now,
    )
    .await?;
    let response = json!({ "version": next });
    let digest = digest_of(action, "global", &body)?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        action,
        "global",
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}

async fn update(
    db: &mut SqliteConnection,
    version: i64,
    config: Config,
    now: i64,
    reset: bool,
) -> Result<i64, AuthFailure> {
    let generation = config
        .generation
        .map(|p| serde_json::to_string(&p))
        .transpose()
        .map_err(|_| AuthFailure::Unavailable)?;
    let next: Option<i64> = sqlx::query_scalar(
        "UPDATE recommendation_preferences SET version=version+1,generation=?
         WHERE id=1 AND version=? RETURNING version",
    )
    .bind(generation)
    .bind(version)
    .fetch_optional(&mut *db)
    .await?;
    let next = next.ok_or(AuthFailure::SyncConflict)?;
    for rule in config.rules {
        sqlx::query(
            "UPDATE recommendation_schedules SET enabled=?1,interval_days=?2,timezone=?3,local_time=?4,
             automatic_after=?5,anchor=CASE WHEN ?7 THEN '1970-01-01' ELSE anchor END WHERE kind=?6
             AND (enabled IS NOT ?1 OR interval_days IS NOT ?2 OR timezone IS NOT ?3 OR local_time IS NOT ?4
                  OR (?7 AND anchor <> '1970-01-01'))",
        ).bind(rule.enabled).bind(rule.interval_days).bind(rule.timezone).bind(rule.local_time)
            .bind(now).bind(rule.kind).bind(reset).execute(&mut *db).await?;
    }
    sqlx::query("UPDATE recommendation_dispatch SET max_concurrent=?,pause_ms=? WHERE id=1")
        .bind(config.dispatch.max_concurrent)
        .bind(config.dispatch.pause_ms)
        .execute(&mut *db)
        .await?;
    for (kind, days) in [
        ("recording", config.freshness.recording),
        ("artist", config.freshness.artist),
    ] {
        sqlx::query(
            "UPDATE recommendation_schedules SET automatic_after=?1 WHERE kind='radio_'||?2
             AND (SELECT freshness_days FROM radio_snapshot_policy WHERE seed_kind=?2)<>?3",
        )
        .bind(now)
        .bind(kind)
        .bind(days)
        .execute(&mut *db)
        .await?;
        sqlx::query("UPDATE radio_snapshot_policy SET freshness_days=? WHERE seed_kind=?")
            .bind(days)
            .bind(kind)
            .execute(&mut *db)
            .await?;
    }
    Ok(next)
}

async fn channels(database: &SqlitePool) -> Result<Value, AuthFailure> {
    // No paths, model manifests, weights, user identifiers or personal events in this reply.
    let (model, vector): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM embedding_models WHERE status='allowed'),
                EXISTS(SELECT 1 FROM embedding_models m JOIN embeddings e ON e.model_id=m.id
                       AND e.version=m.version WHERE m.status='allowed')",
    )
    .fetch_one(database)
    .await?;
    let configured = std::env::var_os("MEOWWAVE_CATALOG_PATH").filter(|v| !v.is_empty());
    let permission = std::env::var("MEOWWAVE_CATALOG_SERVE_LOCAL").as_deref() == Ok("1");
    let catalog = if let Some(path) = configured {
        let path = std::path::PathBuf::from(path);
        if permission {
            match tokio::time::timeout(
                Duration::from_millis(350),
                meowwave_native_music::catalog_snapshot::Snapshot::open(&path),
            )
            .await
            {
                Ok(Some(_)) => "available",
                Ok(None) => "unavailable",
                Err(_) => "unknown",
            }
        } else {
            match tokio::time::timeout(
                Duration::from_millis(350),
                tokio::fs::try_exists(path.join("current.json")),
            )
            .await
            {
                Ok(Ok(true)) => "not_allowed",
                Ok(Ok(false)) => "unavailable",
                _ => "unknown",
            }
        }
    } else {
        "not_configured"
    };
    Ok(json!({ "catalog": catalog, "catalog_allowed": permission,
        "local_import_allowed": std::env::var("MEOWWAVE_CATALOG_ALLOW_LOCAL_IMPORT").as_deref() == Ok("1"),
        "catalog_signals": if catalog == "available" { "available" } else { catalog },
        "embedding_signals": if vector { "available" } else if model { "unavailable" } else { "not_allowed" },
        "embeat_model": "not_integrated",
    }))
}
