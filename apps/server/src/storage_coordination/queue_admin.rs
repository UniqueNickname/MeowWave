//! Owner operations are separate from node credentials and auto-fill policy.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

mod diagnostics;
mod rows;
use rows::{BatchRow, DeleteCandidate, InventoryRow};

use super::{admin::require_owner, StorageState};
use crate::auth::{idempotency_key, local_peer, now_ms, AuthFailure};
use crate::operations::{audit, digest_of, replay_guard, respond, save_receipt};

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/admin/storage/queue", get(queue))
        .route("/v1/admin/storage/batches", post(create_batch))
        .route("/v1/admin/storage/batches/cancel", post(cancel_batch))
        .route("/v1/admin/storage/jobs/retry", post(retry_job))
        .route("/v1/admin/storage/jobs/cancel", post(cancel_job))
        .route("/v1/admin/storage/queue/clear", post(clear_history))
}

#[derive(Serialize, sqlx::FromRow)]
struct JobRow {
    id: String,
    recording_id: Option<String>,
    release_id: Option<String>,
    kind: String,
    quality_profile: String,
    status: String,
    attempt: i64,
    next_attempt_at: i64,
    error_code: Option<String>,
    batch_id: Option<String>,
    title: Option<String>,
    local_import: bool,
    #[serde(skip)]
    fence: i64,
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostics: Option<diagnostics::Diagnostics>,
}

async fn queue(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin().await?;
    require_owner(&mut tx, &headers).await?;
    let counts: Vec<(String, i64)> =
        sqlx::query_as("SELECT status, count(*) FROM storage_visible_jobs GROUP BY status")
            .fetch_all(&mut *tx)
            .await?;
    let mut items: Vec<JobRow> = sqlx::query_as(
        "SELECT id, recording_id, release_id, kind, quality_profile, status, attempt, next_attempt_at,
                error_code, batch_id, fence,
                (kind IN ('resolve','audio') AND quality_profile<>'playback' AND status IN ('queued','retry','running','failed')
                  AND EXISTS (SELECT 1 FROM storage_local_import_targets t
                              WHERE t.recording_id=storage_jobs.recording_id)) AS local_import,
                coalesce(
                    (SELECT substr(coalesce((SELECT ar.name || ' — ' FROM catalog_display_credits c
                     JOIN canonical_artist_display_names ar ON ar.id = c.artist_id
                     WHERE c.recording_id = r.id ORDER BY c.position LIMIT 1), '')
                     || r.title, 1, 200) FROM recordings r
                     WHERE r.id = storage_jobs.recording_id),
                    (SELECT substr(r.title, 1, 200) FROM releases r
                     WHERE r.id = storage_jobs.release_id)
                ) AS title
         FROM storage_visible_jobs AS storage_jobs
         ORDER BY CASE WHEN status IN ('retry','failed') AND error_code='MONOCHROME_AUTH_REQUIRED' THEN -1
                  WHEN status='running' THEN 0 WHEN status='failed' THEN 1
                  WHEN status='retry' AND waiting_for_source=0 THEN 2 WHEN status='queued' THEN 3
                  WHEN status='retry' THEN 4 ELSE 5 END,
                  created_at DESC, id DESC LIMIT 100",
    )
    .fetch_all(&mut *tx)
    .await?;
    let batches: Vec<BatchRow> = sqlx::query_as(
        "SELECT b.id, b.scope, b.created_at, b.cancelled_at,
                (SELECT count(*) FROM storage_jobs j WHERE j.batch_id = b.id
                 AND j.status IN ('queued', 'running', 'retry')) AS active_jobs
         FROM storage_batches b WHERE b.history_hidden = 0 OR EXISTS (
             SELECT 1 FROM storage_jobs j WHERE j.batch_id = b.id
             AND j.status IN ('queued', 'running', 'retry')
         ) ORDER BY b.created_at DESC, b.id DESC LIMIT 50",
    )
    .fetch_all(&mut *tx)
    .await?;
    let inventory: Vec<InventoryRow> = sqlx::query_as(
        "SELECT n.id AS node_id,
                count(CASE WHEN o.status = 'ready' AND o.generation = n.generation THEN 1 END) AS ready,
                count(CASE WHEN o.status = 'pending' OR o.generation <> n.generation THEN 1 END) AS pending,
                count(CASE WHEN o.status = 'missing' AND o.generation = n.generation THEN 1 END) AS missing,
                count(CASE WHEN o.status = 'corrupt' AND o.generation = n.generation THEN 1 END) AS corrupt,
                coalesce(sum(CASE WHEN o.status = 'ready' AND o.generation = n.generation
                    THEN o.size_bytes ELSE 0 END), 0) AS ready_bytes,
                (SELECT coalesce(sum(c.size_bytes),0) FROM
                   (SELECT max(size_bytes) AS size_bytes FROM storage_cache_entries
                    WHERE node_id=n.id AND generation=n.generation GROUP BY digest) c) AS cache_bytes,
                (SELECT count(DISTINCT digest) FROM storage_cache_entries
                    WHERE node_id=n.id AND generation=n.generation) AS cache_entries
         FROM storage_nodes n LEFT JOIN storage_objects o ON o.node_id = n.id
         WHERE n.forgotten = 0
         GROUP BY n.id ORDER BY n.id LIMIT 100",
    )
    .fetch_all(&mut *tx)
    .await?;
    let deletion_candidates: Vec<DeleteCandidate> = sqlx::query_as(
        "SELECT o.node_id, o.object_key, o.size_bytes, o.status,
                (SELECT count(*) FROM storage_audio_objects a
                    WHERE a.node_id = o.node_id AND a.object_key = o.object_key)
                + (SELECT count(*) FROM storage_artwork_objects a
                    WHERE a.node_id = o.node_id AND a.object_key = o.object_key)
                + (SELECT count(*) FROM background_artwork_objects a WHERE a.node_id = o.node_id AND a.object_key = o.object_key) AS \"references\"
         FROM storage_objects o JOIN storage_nodes n ON n.id = o.node_id
         WHERE n.enabled = 1 AND n.revoked_at IS NULL
           AND o.status IN ('ready', 'corrupt')
         ORDER BY o.size_bytes DESC, o.node_id, o.object_key LIMIT 50",
    )
    .fetch_all(&mut *tx)
    .await?;
    diagnostics::attach(
        &mut tx,
        &mut items,
        now_ms().ok_or(AuthFailure::Unavailable)?,
    )
    .await?;
    tx.commit().await?;
    let mut totals = json!({
        "queued": 0, "running": 0, "retry": 0, "failed": 0,
        "completed": 0, "cancelled": 0
    });
    for (status, count) in counts {
        totals[status] = json!(count);
    }
    Ok(respond(
        StatusCode::OK,
        Some(
            json!({"counts": totals, "items": items, "batches": batches, "inventory": inventory, "deletion_candidates": deletion_candidates}),
        ),
    ))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BatchInput {
    scope: String,
}

async fn create_batch(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<BatchInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.scope != "all_intents" {
        return Err(AuthFailure::Validation);
    }
    let body = json!({"scope": input.scope});
    mutate(&state, &headers, "storage_batch_create", "global", body).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelInput {
    batch_id: Uuid,
}

async fn cancel_batch(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<CancelInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let target = input.batch_id.to_string();
    mutate(
        &state,
        &headers,
        "storage_batch_cancel",
        &target,
        json!({"batch_id": target}),
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetryInput {
    job_id: String,
}

async fn retry_job(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<RetryInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !(1..=64).contains(&input.job_id.len())
        || !input
            .job_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(AuthFailure::Validation);
    }
    mutate(
        &state,
        &headers,
        "storage_job_retry",
        &input.job_id,
        json!({"job_id": input.job_id}),
    )
    .await
}

async fn cancel_job(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<RetryInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !(1..=64).contains(&input.job_id.len())
        || !input
            .job_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(AuthFailure::Validation);
    }
    mutate(
        &state,
        &headers,
        "storage_job_cancel",
        &input.job_id,
        json!({"job_id": input.job_id}),
    )
    .await
}

async fn clear_history(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    mutate(
        &state,
        &headers,
        "storage_history_clear",
        "global",
        json!({}),
    )
    .await
}

async fn mutate(
    state: &StorageState,
    headers: &HeaderMap,
    action: &str,
    target: &str,
    body: Value,
) -> Result<Response, AuthFailure> {
    let request_id = idempotency_key(headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_owner(&mut tx, headers).await?;
    let digest = digest_of(action, target, &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request_id,
        action,
        target,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let response = match action {
        "storage_batch_create" => enqueue_batch(&mut tx, now).await?,
        "storage_batch_cancel" => cancel(&mut tx, target, now).await?,
        "storage_job_retry" => retry(&mut tx, target).await?,
        "storage_job_cancel" => cancel_job_target(&mut tx, target, now).await?,
        "storage_history_clear" => hide_history(&mut tx).await?,
        _ => return Err(AuthFailure::Validation),
    };
    audit(
        &mut tx,
        &actor,
        action,
        "storage_queue",
        target,
        &request_id,
        now,
    )
    .await?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request_id,
        action,
        target,
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}

async fn enqueue_batch(tx: &mut Transaction<'_, Sqlite>, now: i64) -> Result<Value, AuthFailure> {
    // Deduplicate repeated manual requests while a batch still has work.
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT b.id FROM storage_batches b
         WHERE b.scope = 'all_intents' AND b.cancelled_at IS NULL AND EXISTS (
             SELECT 1 FROM storage_jobs j WHERE j.batch_id = b.id
             AND j.status IN ('queued', 'running', 'retry')
         ) ORDER BY b.created_at, b.id LIMIT 1",
    )
    .fetch_optional(&mut **tx)
    .await?;
    let id = existing.unwrap_or_else(|| Uuid::new_v4().to_string());
    sqlx::query(
        "INSERT INTO storage_batches (id, scope, created_at)
         VALUES (?, 'all_intents', ?) ON CONFLICT(id) DO NOTHING",
    )
    .bind(&id)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    super::plan::enqueue_missing(tx, now, Some(&id), true, super::PRIORITY_IMPORT).await?;
    sqlx::query(
        "UPDATE storage_jobs SET batch_id = ? WHERE quality_profile<>'playback' AND status IN ('queued', 'running', 'retry')
         AND (batch_id IS NULL OR EXISTS (
             SELECT 1 FROM storage_batches b WHERE b.id = storage_jobs.batch_id
             AND b.cancelled_at IS NOT NULL
         ))",
    )
    .bind(&id)
    .execute(&mut **tx)
    .await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_jobs WHERE batch_id = ?
         AND status IN ('queued', 'running', 'retry')",
    )
    .bind(&id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(json!({"batch_id": id, "scope": "all_intents", "active_jobs": count}))
}

async fn cancel(
    tx: &mut Transaction<'_, Sqlite>,
    batch: &str,
    now: i64,
) -> Result<Value, AuthFailure> {
    let changed = sqlx::query(
        "UPDATE storage_batches SET cancelled_at = coalesce(cancelled_at, ?) WHERE id = ?",
    )
    .bind(now)
    .bind(batch)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(AuthFailure::JobNotFound);
    }
    // Cancel the manual override, not the durable automatic intent.
    // A running worker loses its lease and cannot publish using that fence.
    sqlx::query(
        "UPDATE storage_jobs SET status = CASE WHEN waiting_for_source=1 THEN 'retry' ELSE 'queued' END, node_id = NULL, lease_until = NULL,
             lease_generation = NULL, next_attempt_at = 0, attempt = max(0, attempt - 1),
             error_code = CASE WHEN waiting_for_source=1 THEN 'WAITING_FOR_SOURCE' ELSE 'BATCH_CANCELLED' END
         WHERE batch_id = ? AND status = 'running'",
    )
    .bind(batch)
    .execute(&mut **tx)
    .await?;
    Ok(json!({"changed": true}))
}

async fn cancel_job_target(
    tx: &mut Transaction<'_, Sqlite>,
    job: &str,
    now: i64,
) -> Result<Value, AuthFailure> {
    let changed = sqlx::query(
        "UPDATE storage_jobs AS j SET status = 'cancelled', waiting_for_source=0,
             error_code = CASE WHEN j.quality_profile='playback' THEN 'CACHE_REQUEST_CANCELLED' ELSE 'OWNER_CANCELLED' END,
             node_id = NULL, lease_until = NULL, lease_generation = NULL,
             next_attempt_at = CASE WHEN j.quality_profile='playback' THEN ?2+60000 ELSE 0 END
         WHERE j.status IN ('queued', 'running', 'retry', 'failed')
           AND EXISTS (SELECT 1 FROM storage_jobs k WHERE k.id = ?1
             AND k.recording_id IS j.recording_id AND k.release_id IS j.release_id
             AND (k.quality_profile='playback')=(j.quality_profile='playback')
             AND k.status IN ('queued','running','retry','failed','cancelled'))",
    )
    .bind(job).bind(now).execute(&mut **tx).await?.rows_affected();
    if changed == 0 {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(json!({"changed": true}))
}

async fn retry(tx: &mut Transaction<'_, Sqlite>, job: &str) -> Result<Value, AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let changed = sqlx::query(
        "UPDATE storage_jobs AS j SET status='queued',attempt=0,error_code=NULL,next_attempt_at=0,history_hidden=0,waiting_for_source=0
         WHERE j.id=?1 AND ((j.quality_profile<>'playback' AND (j.recording_id IS NULL OR EXISTS (
             SELECT 1 FROM storage_authorized_audio i WHERE i.recording_id=j.recording_id
         ))) OR (j.quality_profile='playback' AND EXISTS (
             SELECT 1 FROM storage_online_requests r WHERE r.recording_id=j.recording_id AND r.last_seen>?2
         ))) AND (j.status='failed' OR (j.status='retry' AND j.waiting_for_source=1)
             OR (j.status='cancelled' AND j.error_code IN ('OWNER_CANCELLED','CACHE_REQUEST_CANCELLED')))
         AND NOT EXISTS (SELECT 1 FROM storage_jobs k WHERE k.id<>j.id
           AND (k.kind=j.kind OR (k.kind IN ('resolve','audio') AND j.kind IN ('resolve','audio')))
           AND k.quality_profile=j.quality_profile AND k.recording_id IS j.recording_id
           AND k.release_id IS j.release_id AND k.status IN ('queued','running','retry'))",
    ).bind(job).bind(now-60000).execute(&mut **tx).await?.rows_affected();
    if changed == 0 {
        return Err(AuthFailure::SyncConflict);
    }
    sqlx::query(
        "UPDATE storage_jobs AS j SET error_code=NULL
         WHERE j.status='cancelled' AND j.error_code IN ('OWNER_CANCELLED','CACHE_REQUEST_CANCELLED')
         AND EXISTS (SELECT 1 FROM storage_jobs k WHERE k.id=?
           AND k.recording_id IS j.recording_id AND k.release_id IS j.release_id
           AND (k.quality_profile='playback')=(j.quality_profile='playback'))",
    ).bind(job).execute(&mut **tx).await?;
    Ok(json!({"changed":true}))
}

async fn hide_history(tx: &mut Transaction<'_, Sqlite>) -> Result<Value, AuthFailure> {
    // Keep lease/completion receipts and durable collection intents intact.
    let jobs = sqlx::query(
        "UPDATE storage_jobs SET history_hidden = 1
         WHERE history_hidden = 0 AND status IN ('failed', 'completed', 'cancelled')
           AND error_code IS NOT 'OWNER_CANCELLED'",
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();
    let batches = sqlx::query(
        "UPDATE storage_batches AS b SET history_hidden = 1
         WHERE history_hidden = 0 AND NOT EXISTS (
             SELECT 1 FROM storage_jobs j WHERE j.batch_id = b.id
             AND j.status IN ('queued', 'running', 'retry')
         )",
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok(json!({"changed": jobs + batches > 0}))
}
