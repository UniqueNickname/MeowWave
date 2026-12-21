//! Admin AI settings. The key stays server-side: responses carry only its
//! masked tail, and the connection check proves a real structured generation.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde_json::json;
use sqlx::SqliteConnection;

use super::AdminState;
use crate::{
    ai::{openai, Settings, CHECK_TIMEOUT, DEFAULT_BASE_URL},
    auth::{idempotency_key, local_peer, now_ms, require_admin, AuthFailure},
    operations::{audit, digest_of, replay_guard, respond, save_receipt},
};

mod model;
use model::{keep_stored_key, Change, Config};

pub(super) async fn get(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let settings: Settings =
        sqlx::query_as("SELECT version,enabled,base_url,api_key,model FROM ai_settings WHERE id=1")
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "version": settings.version,
            "config": {
                "enabled": settings.enabled,
                "base_url": settings.base_url,
                "api_key": settings.masked_key(),
                "model": settings.model,
            },
        })),
    ))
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
    let action = "ai_settings";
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
    let next = update(&mut tx, version, config, reset, now).await?;
    audit(
        &mut tx,
        &actor,
        if reset {
            "reset_ai_settings"
        } else {
            "update_ai_settings"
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

/// The check runs outside the write transaction: a slow local model must not
/// hold the writer. It performs a real generation with structured validation.
pub(super) async fn check(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<Config>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let Json(config) = input.map_err(|_| AuthFailure::Validation)?;
    if !config.valid() {
        return Err(AuthFailure::Validation);
    }
    let stored: Option<String> = sqlx::query_scalar("SELECT api_key FROM ai_settings WHERE id=1")
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    let settings = Settings {
        version: 1,
        enabled: config.enabled,
        base_url: Some(config.base_url.unwrap_or_else(|| DEFAULT_BASE_URL.into())),
        api_key: keep_stored_key(config.api_key, stored),
        model: config.model,
    };
    match openai::connection_check(&settings, CHECK_TIMEOUT).await {
        Ok(latency_ms) => Ok(respond(
            StatusCode::OK,
            Some(json!({ "ok": true, "latency_ms": latency_ms })),
        )),
        Err(error) => Ok(respond(
            StatusCode::BAD_GATEWAY,
            Some(json!({ "ok": false, "reason": error.reason() })),
        )),
    }
}

async fn update(
    db: &mut SqliteConnection,
    version: i64,
    config: Config,
    reset: bool,
    _now: i64,
) -> Result<i64, AuthFailure> {
    let stored: Option<String> = sqlx::query_scalar("SELECT api_key FROM ai_settings WHERE id=1")
        .fetch_one(&mut *db)
        .await?;
    let config = if reset {
        Config::defaults()
    } else {
        Config {
            api_key: keep_stored_key(config.api_key, stored),
            ..config
        }
    };
    let next: Option<i64> = sqlx::query_scalar(
        "UPDATE ai_settings SET version=version+1,enabled=?,base_url=?,api_key=?,model=?
         WHERE id=1 AND version=? RETURNING version",
    )
    .bind(config.enabled)
    .bind(config.base_url)
    .bind(config.api_key)
    .bind(config.model)
    .bind(version)
    .fetch_optional(&mut *db)
    .await?;
    next.ok_or(AuthFailure::SyncConflict)
}
