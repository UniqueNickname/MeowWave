use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, DefaultBodyLimit, Path, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{embeddings, resolve_track, Catalog, EMBEDDING_BODY_LIMIT};
use crate::auth::{local_peer, now_ms, require_active, ActiveAccount, AuthFailure};
use crate::scheduler::embedding::{job_id, slot, EMBEDDING_JOB_KIND};

mod finish;

const LEASE_MS: i64 = 90_000;

pub(super) fn routes() -> Router<Arc<Catalog>> {
    Router::new()
        .route("/v1/me/embedding-analysis/model", get(model))
        .route("/v1/me/embedding-analysis/claims", post(claim))
        .route(
            "/v1/me/embedding-analysis/claims/{id}/{operation}",
            post(finish::update).layer(DefaultBodyLimit::max(EMBEDDING_BODY_LIMIT)),
        )
}

fn response(value: Value) -> Response {
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(value),
    )
        .into_response()
}

async fn trusted(
    db: &mut SqliteConnection,
    headers: &HeaderMap,
) -> Result<ActiveAccount, AuthFailure> {
    let account = require_active(&mut *db, headers).await?;
    if !account.desktop_authorized {
        return Err(AuthFailure::Forbidden);
    }
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devices d JOIN embedding_analysis_trusted_devices t
           ON (t.user_id, t.device_id) = (d.user_id, d.id)
         WHERE d.user_id = ? AND d.id = ? AND d.platform = 'windows' AND d.revoked_at IS NULL)",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .fetch_one(db)
    .await?;
    allowed.then_some(account).ok_or(AuthFailure::Forbidden)
}

#[derive(sqlx::FromRow)]
pub(super) struct Model {
    pub(super) id: String,
    pub(super) version: String,
    pub(super) dim: i64,
    artifact_digest: String,
    manifest: String,
}

pub(super) async fn active_model(db: &mut SqliteConnection) -> Result<Option<Model>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT id, version, dim, artifact_digest, manifest FROM embedding_models
         WHERE status = 'allowed' AND json_extract(manifest, '$.runtime') = 'onnxruntime'
         ORDER BY updated_at DESC, id LIMIT 1",
    )
    .fetch_optional(db)
    .await?)
}

async fn model(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = catalog.database.begin().await?;
    trusted(&mut tx, &headers).await?;
    let model = active_model(&mut tx).await?;
    tx.commit().await?;
    let model = if let Some(model) = model {
        let manifest: Value =
            serde_json::from_str(&model.manifest).map_err(|_| AuthFailure::Unavailable)?;
        json!({ "id": model.id, "version": model.version, "dim": model.dim, "artifact_digest": model.artifact_digest, "manifest": manifest })
    } else {
        Value::Null
    };
    let config = crate::config::ServerConfig::from_env().map_err(|_| AuthFailure::Unavailable)?;
    Ok(response(json!({
        "model": model,
        "parallelism_limit": config.embedding_concurrent_analyses.min(20)
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimInput {
    recording_id: Uuid,
    model_id: String,
    model_version: String,
    artifact_digest: String,
    file_digest: String,
}

async fn ready(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: &str,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM device_availability WHERE user_id = ? AND device_id = ?
         AND recording_id = ? AND state = 'available')",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(recording)
    .fetch_one(db)
    .await
}

async fn claim(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    input: Result<Json<ClaimInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !embeddings::valid_digest(&input.artifact_digest)
        || !embeddings::valid_digest(&input.file_digest)
    {
        return Err(AuthFailure::Validation);
    }
    let config = crate::config::ServerConfig::from_env().map_err(|_| AuthFailure::Unavailable)?;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = trusted(&mut tx, &headers).await?;
    catalog.charge_embedding_claim(&account.user_id)?;
    let model = active_model(&mut tx)
        .await?
        .filter(|m| {
            m.id == input.model_id
                && m.version == input.model_version
                && m.artifact_digest == input.artifact_digest
        })
        .ok_or(AuthFailure::EmbeddingModelNotAdmitted)?;
    let recording = resolve_track(&mut tx, &input.recording_id.to_string())
        .await?
        .ok_or(AuthFailure::TrackNotFound)?
        .id
        .to_string();
    if !ready(&mut tx, &account, &recording).await? {
        return Err(AuthFailure::Forbidden);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let body = grant(
        &mut tx,
        &account,
        &recording,
        &model,
        &input.file_digest,
        config.embedding_concurrent_analyses,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(response(body))
}

async fn grant(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: &str,
    model: &Model,
    digest: &str,
    cap: u64,
    now: i64,
) -> Result<Value, AuthFailure> {
    let cached: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM embeddings WHERE recording_id = ? AND model_id = ? AND version = ? AND trust = 1)",
    )
    .bind(recording).bind(&model.id).bind(&model.version).fetch_one(&mut *db).await?;
    if cached {
        return Ok(json!({ "state": "cached" }));
    }
    let slot = slot(&model.id, &model.version);
    let id = job_id(recording, &slot).to_string();
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         VALUES (?, ?, ?, ?, 'queued', ?5, ?5) ON CONFLICT(kind, scope, slot) DO NOTHING",
    )
    .bind(&id)
    .bind(EMBEDDING_JOB_KIND)
    .bind(recording)
    .bind(slot)
    .bind(now)
    .execute(&mut *db)
    .await?;
    let owned: Option<(i64, i64)> = sqlx::query_as(
        "SELECT j.fence, j.lease_until FROM jobs j JOIN embedding_analysis_leases l ON l.job_id = j.id
         WHERE j.id = ? AND l.user_id = ? AND l.device_id = ? AND l.file_digest = ?
           AND j.fence = l.fence AND l.outcome = 'leased' AND j.status = 'running' AND j.lease_until > ?",
    )
    .bind(&id).bind(&account.user_id).bind(&account.device_id).bind(digest).bind(now)
    .fetch_optional(&mut *db).await?;
    if let Some((fence, until)) = owned {
        return Ok(lease_json(&id, recording, fence, until));
    }
    let until = now + LEASE_MS;
    let fence: Option<i64> = sqlx::query_scalar(
        "UPDATE jobs SET status = 'running', fence = fence + 1, attempt = attempt + 1,
           last_started_at = ?1, lease_until = ?2, error_code = NULL
         WHERE id = ?3 AND (status <> 'running' OR lease_until <= ?1)
           AND (status <> 'retry' OR next_attempt_at <= ?1)
           AND (SELECT count(*) FROM jobs WHERE kind = 'embedding_analysis' AND status = 'running' AND lease_until > ?1) < ?4
           AND (SELECT count(*) FROM embedding_analysis_leases l JOIN jobs j ON j.id = l.job_id
               WHERE l.device_id = ?5 AND l.outcome = 'leased' AND j.fence = l.fence AND j.status = 'running' AND j.lease_until > ?1
           ) < 20
         RETURNING fence",
    )
    .bind(now).bind(until).bind(&id).bind(cap.min(64) as i64).bind(&account.device_id)
    .fetch_optional(&mut *db).await?;
    let Some(fence) = fence else {
        let reason: String = sqlx::query_scalar(
            "SELECT CASE
                WHEN status='retry' AND next_attempt_at>?2 THEN 'retry'
                WHEN status='running' AND lease_until>?2 THEN 'leased'
                ELSE 'capacity' END FROM jobs WHERE id=?1",
        )
        .bind(&id)
        .bind(now)
        .fetch_one(&mut *db)
        .await?;
        return Ok(json!({ "state": "busy", "reason": reason }));
    };
    sqlx::query(
        "INSERT INTO embedding_analysis_leases
           (job_id, user_id, device_id, fence, model_id, model_version, artifact_digest, file_digest, outcome)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'leased')
         ON CONFLICT(job_id) DO UPDATE SET user_id = excluded.user_id, device_id = excluded.device_id,
           fence = excluded.fence, model_id = excluded.model_id, model_version = excluded.model_version,
           artifact_digest = excluded.artifact_digest, file_digest = excluded.file_digest,
           outcome = 'leased', result_digest = NULL",
    )
    .bind(&id).bind(&account.user_id).bind(&account.device_id).bind(fence)
    .bind(&model.id).bind(&model.version).bind(&model.artifact_digest).bind(digest)
    .execute(db).await?;
    Ok(lease_json(&id, recording, fence, until))
}

fn lease_json(id: &str, recording: &str, fence: i64, until: i64) -> Value {
    json!({ "state": "leased", "id": id, "recording_id": recording, "fence": fence, "lease_until_ms": until })
}
