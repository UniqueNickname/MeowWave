//! Server-owned queue. Claiming never implies permission to obtain a file;
//! successful publication will require a validated asset and entitlement.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{Sqlite, Transaction};

use super::{nodes::authenticate_node, StorageState};
use crate::auth::{local_peer, now_ms, AuthFailure};
use crate::operations::respond;

pub(super) const LEASE_MS: i64 = 60_000;
const HEARTBEAT_MS: i64 = 60_000;
const MAX_ATTEMPTS: i64 = 6;

/// Stored audio acquisition priorities, highest first (full scale is
/// documented in migration 0159). Live playback presence re-orders `claim`
/// above every stored value; see playback.rs.
pub(crate) const PRIORITY_MANUAL_DOWNLOAD: i64 = 60;
pub(crate) const PRIORITY_IMPORT: i64 = 40;
pub(crate) const PRIORITY_AUTO_DOWNLOAD: i64 = 20;
pub(crate) const PRIORITY_UPGRADE: i64 = 10;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/jobs/claim", post(claim))
        .route("/v1/storage/jobs/renew", post(renew))
        .route("/v1/storage/jobs/fail", post(fail))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Resolve,
    Audio,
    Artwork,
    #[serde(skip)]
    Download,
}

impl Kind {
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            Self::Resolve => "resolve",
            Self::Audio => "audio",
            Self::Artwork => "artwork",
            Self::Download => "download",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimInput {
    generation: i64,
    policy_revision: i64,
    kind: Kind,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LeaseInput {
    generation: i64,
    policy_revision: i64,
    job_id: String,
    fence: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct Job {
    pub(super) id: String,
    pub(super) recording_id: Option<String>,
    pub(super) release_id: Option<String>,
    pub(super) kind: String,
    pub(super) quality_profile: String,
    pub(super) attempt: i64,
    pub(super) fence: i64,
    pub(super) lease_until: i64,
}

#[derive(sqlx::FromRow)]
pub(super) struct Gate {
    pub(super) auto_fill_enabled: bool,
    pub(super) max_concurrent_jobs: i64,
    pub(super) revision: i64,
    pub(super) node_max_concurrent_jobs: Option<i64>,
    pub(super) preferred: bool,
    pub(super) role: String,
}

pub(super) async fn gate(
    tx: &mut Transaction<'_, Sqlite>,
    node: &str,
    policy_revision: i64,
    now: i64,
) -> Result<Gate, AuthFailure> {
    let gate: Gate = sqlx::query_as(
        "SELECT p.auto_fill_enabled, p.max_concurrent_jobs, p.revision,
                n.max_concurrent_jobs AS node_max_concurrent_jobs, n.preferred, n.role
         FROM storage_policy p CROSS JOIN storage_nodes n
         WHERE p.singleton = 1 AND n.id = ? AND n.last_heartbeat > ?
           AND n.disk_free_bytes > 0",
    )
    .bind(node)
    .bind(now - HEARTBEAT_MS)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AuthFailure::SyncConflict)?;
    if gate.revision != policy_revision {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(gate)
}

pub(super) async fn expire_leases(
    tx: &mut Transaction<'_, Sqlite>,
    now: i64,
) -> Result<(), AuthFailure> {
    // Recovery includes revoked nodes and replaced credentials, not just timeouts.
    sqlx::query(
        "UPDATE storage_jobs SET
             status = CASE WHEN attempt >= ?1 THEN 'failed' ELSE 'retry' END,
             next_attempt_at = ?2 + min(300000, 1000 * (1 << min(attempt, 8)))
                               + abs(random() % 1000),
             error_code = CASE WHEN error_code = 'SOURCE_UNAVAILABLE' THEN error_code ELSE 'LEASE_EXPIRED' END,
             node_id = NULL, lease_until = NULL, lease_generation = NULL
         WHERE status = 'running' AND (
             lease_until <= ?2 OR NOT EXISTS (
                 SELECT 1 FROM storage_nodes n WHERE n.id = storage_jobs.node_id
                 AND n.enabled = 1 AND n.revoked_at IS NULL
                 AND n.generation = storage_jobs.lease_generation
             )
         )",
    )
    .bind(MAX_ATTEMPTS)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn claim(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<ClaimInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let gate = gate(&mut tx, &node, input.policy_revision, now).await?;
    // The local Storage claim can resolve recordings, download directly and
    // store artwork. External audio workers must use the ticketed download
    // claim so the built-in Storage retains ownership of published objects.
    if gate.role != "builtin" {
        return Err(AuthFailure::Forbidden);
    }
    expire_leases(&mut tx, now).await?;
    let job = claim_job(&mut tx, &node, input.generation, input.kind, &gate, now).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"job": job}))))
}

/// Shared queue selection for the built-in claim and the download workers:
/// lease recovery, per-node and global limits, preferred nodes and live
/// playback presence all apply identically. A preferred node only reserves
/// work that its role can actually claim: built-in Storage claims any kind,
/// whereas external download workers take resolve and audio work, not artwork.
pub(super) async fn claim_job(
    tx: &mut Transaction<'_, Sqlite>,
    node: &str,
    generation: i64,
    kind: Kind,
    gate: &Gate,
    now: i64,
) -> Result<Option<Job>, AuthFailure> {
    super::plan::fence_unpermitted(tx).await?;
    if !matches!(kind, Kind::Artwork) {
        super::plan::finish_available_audio(tx).await?;
    }
    let running: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_jobs WHERE status = 'running'")
            .fetch_one(&mut **tx)
            .await?;
    let node_running: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_jobs WHERE status = 'running' AND node_id = ?",
    )
    .bind(node)
    .fetch_one(&mut **tx)
    .await?;
    // The node limit is capped by the global policy: a node never raises the
    // shared ceiling, only lowers its own share of it.
    let node_limit = gate
        .node_max_concurrent_jobs
        .map_or(gate.max_concurrent_jobs, |max| {
            max.min(gate.max_concurrent_jobs)
        });
    let deleting: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM storage_deletions WHERE node_id = ?
         AND completed_at IS NULL)",
    )
    .bind(node)
    .fetch_one(&mut **tx)
    .await?;
    let job: Option<Job> = if deleting
        || running >= gate.max_concurrent_jobs
        || node_running >= node_limit
    {
        None
    } else {
        sqlx::query_as(
            "WITH RECURSIVE preferred(recording_id,device_id) AS (
                 SELECT d.recording_id,d.device_id FROM device_availability d
                 JOIN devices dev ON dev.id=d.device_id AND dev.revoked_at IS NULL
                 JOIN users u ON u.id=d.user_id AND u.status='active'
                 WHERE d.state='available'
                 UNION SELECT r.merged_to,p.device_id FROM preferred p
                 JOIN recordings r ON r.id=p.recording_id WHERE r.merged_to IS NOT NULL
             )
             UPDATE storage_jobs SET status = 'running', attempt = attempt + 1,
                 fence = fence + 1, node_id = ?1, lease_generation = ?2,
                 lease_until = ?3, error_code = NULL
             WHERE id = (
                 SELECT j.id FROM storage_jobs j
                 WHERE (j.kind = ?4 OR (?4 = 'download' AND j.kind IN ('resolve', 'audio')))
                   AND (j.quality_profile='original' OR j.quality_profile LIKE 'improve:%')
                   AND j.status IN ('queued', 'retry')
                   AND j.next_attempt_at <= ?5 AND j.attempt < ?6
                   AND (?7 OR EXISTS (
                       SELECT 1 FROM storage_batches b WHERE b.id = j.batch_id
                       AND b.cancelled_at IS NULL
                   ))
                 AND (j.quality_profile LIKE 'improve:%' OR NOT EXISTS (
                     SELECT 1 FROM storage_local_import_targets local_import
                     WHERE local_import.recording_id=j.recording_id))
                 AND (j.quality_profile LIKE 'improve:%' OR NOT EXISTS (
                     SELECT 1 FROM preferred p WHERE (p.recording_id=j.recording_id
                       OR EXISTS (SELECT 1 FROM release_tracks t
                         WHERE t.release_id=j.release_id AND t.recording_id=p.recording_id))
                     AND (j.created_at > ?5-30000 OR EXISTS (
                       SELECT 1 FROM storage_client_upload_presence live
                       WHERE live.device_id=p.device_id AND live.last_seen>?5-60000)
                       OR EXISTS (SELECT 1 FROM storage_playback_presence play
                         WHERE play.recording_id=j.recording_id AND play.last_seen>?5-60000))
                     AND NOT EXISTS (SELECT 1 FROM storage_client_upload_skips skip
                       WHERE skip.job_id=j.id AND skip.device_id=p.device_id AND skip.until_ms>?5)
                   ))
                  AND (?8 OR NOT EXISTS (
                      SELECT 1 FROM storage_nodes n2
                      WHERE n2.preferred = 1 AND n2.enabled = 1 AND n2.revoked_at IS NULL
                        AND n2.forgotten = 0 AND n2.last_heartbeat > ?9 AND n2.disk_free_bytes > 0
                        AND n2.id <> ?1
                        AND (n2.role = 'builtin' OR (n2.role = 'external' AND j.kind IN ('resolve', 'audio')))
                        AND (SELECT count(*) FROM storage_jobs rj
                             WHERE rj.status = 'running' AND rj.node_id = n2.id)
                            < min(?10, coalesce(n2.max_concurrent_jobs, ?10))
                        AND (j.recording_id IS NULL OR EXISTS (
                            SELECT 1 FROM recording_sources s
                            WHERE s.recording_id = j.recording_id
                              AND EXISTS (SELECT 1 FROM json_each(n2.capabilities, '$.sources') src
                                          WHERE src.value = s.provider)
                              AND (s.provider NOT IN ('youtube', 'soundcloud', 'flacora')
                                   OR (s.provider IN ('youtube', 'soundcloud')
                                       AND json_extract(n2.capabilities, '$.ytdlp') = 1)
                                   OR (s.provider = 'flacora'
                                       AND json_extract(n2.capabilities, '$.flacora') = 1))
                        ))
                  ))
                 ORDER BY
                     CASE
                         WHEN j.quality_profile='original' AND EXISTS (SELECT 1 FROM storage_playback_presence now_playing
                           WHERE now_playing.recording_id=j.recording_id AND now_playing.position=0
                             AND now_playing.last_seen>?5-60000) THEN 0
                         WHEN j.quality_profile='original' AND EXISTS (SELECT 1 FROM storage_playback_presence queued
                           WHERE queued.recording_id=j.recording_id AND queued.last_seen>?5-60000) THEN 1
                         ELSE 2
                     END,
                     j.priority DESC, j.created_at, j.id LIMIT 1
             )
             RETURNING id, recording_id, release_id, kind, quality_profile,
                       attempt, fence, lease_until",
        )
        .bind(node)
        .bind(generation)
        .bind(now + LEASE_MS)
        .bind(kind.as_str())
        .bind(now)
        .bind(MAX_ATTEMPTS)
        .bind(gate.auto_fill_enabled)
        .bind(gate.preferred)
        .bind(now - HEARTBEAT_MS)
        .bind(gate.max_concurrent_jobs)
        .fetch_optional(&mut **tx)
        .await?
    };
    Ok(job)
}

pub(super) fn valid_lease(job: &str, fence: i64) -> bool {
    (1..=64).contains(&job.len())
        && job.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && fence > 0
}

async fn renew(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<LeaseInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !valid_lease(&input.job_id, input.fence) {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let gate = gate(&mut tx, &node, input.policy_revision, now).await?;
    super::plan::fence_unpermitted(&mut tx).await?;
    let lease: i64 = sqlx::query_scalar(
        "UPDATE storage_jobs SET lease_until = ?1
         WHERE id = ?2 AND status = 'running' AND node_id = ?3
           AND lease_generation = ?4 AND fence = ?5 AND lease_until > ?6
           AND (recording_id IS NULL OR EXISTS (SELECT 1 FROM storage_authorized_audio a
               WHERE a.recording_id=storage_jobs.recording_id))
           AND (?7 OR EXISTS (
               SELECT 1 FROM storage_batches b WHERE b.id = storage_jobs.batch_id
               AND b.cancelled_at IS NULL
           ))
         RETURNING lease_until",
    )
    .bind(now + LEASE_MS)
    .bind(&input.job_id)
    .bind(node)
    .bind(input.generation)
    .bind(input.fence)
    .bind(now)
    .bind(gate.auto_fill_enabled)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AuthFailure::SyncConflict)?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"lease_until": lease}))))
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum FailureCode {
    SourceUnavailable,
    RightsUnverified,
    InvalidMedia,
    NoBetterQuality,
    DiskFull,
    PermissionDenied,
    IoError,
    DatabaseError,
    Network,
    Cancelled,
    AuthRequired,
    Internal,
}

impl FailureCode {
    fn as_str(&self) -> &'static str {
        match self {
            Self::SourceUnavailable => "SOURCE_UNAVAILABLE",
            Self::RightsUnverified => "RIGHTS_UNVERIFIED",
            Self::InvalidMedia => "INVALID_MEDIA",
            Self::NoBetterQuality => "NO_BETTER_QUALITY",
            Self::DiskFull => "DISK_FULL",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::IoError => "IO_ERROR",
            Self::DatabaseError => "DATABASE_ERROR",
            Self::Network => "NETWORK",
            Self::Cancelled => "CANCELLED",
            Self::AuthRequired => "AUTH_REQUIRED",
            Self::Internal => "INTERNAL",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FailInput {
    generation: i64,
    job_id: String,
    fence: i64,
    error_code: FailureCode,
    retryable: bool,
}

#[derive(sqlx::FromRow)]
struct Report {
    node_id: String,
    generation: i64,
    error_code: String,
    retryable: bool,
    status: String,
    next_attempt_at: i64,
}

async fn fail(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<FailInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !valid_lease(&input.job_id, input.fence) {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let code = input.error_code.as_str();
    let prior: Option<Report> = sqlx::query_as(
        "SELECT node_id, generation, error_code, retryable, status, next_attempt_at
         FROM storage_job_reports WHERE job_id = ? AND fence = ?",
    )
    .bind(&input.job_id)
    .bind(input.fence)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(prior) = prior {
        if prior.node_id != node
            || prior.generation != input.generation
            || prior.error_code != code
            || prior.retryable != input.retryable
        {
            return Err(AuthFailure::SyncConflict);
        }
        tx.commit().await?;
        return Ok(respond(
            StatusCode::OK,
            Some(json!({"status": prior.status, "next_attempt_at": prior.next_attempt_at})),
        ));
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let result: (String, i64) = sqlx::query_as(
        "UPDATE storage_jobs SET
             status = CASE WHEN ?1 AND attempt < ?2 THEN 'retry' ELSE 'failed' END,
             next_attempt_at = ?3 + min(300000, 1000 * (1 << min(attempt, 8)))
                               + abs(random() % 1000),
             error_code = ?4, node_id = NULL, lease_until = NULL, lease_generation = NULL
         WHERE id = ?5 AND status = 'running' AND node_id = ?6 AND lease_generation = ?7
           AND fence = ?8 AND lease_until > ?3
         RETURNING status, next_attempt_at",
    )
    .bind(input.retryable)
    .bind(MAX_ATTEMPTS)
    .bind(now)
    .bind(code)
    .bind(&input.job_id)
    .bind(&node)
    .bind(input.generation)
    .bind(input.fence)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AuthFailure::SyncConflict)?;
    sqlx::query(
        "INSERT INTO storage_job_reports
         (job_id, fence, node_id, generation, error_code, retryable, status, next_attempt_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&input.job_id)
    .bind(input.fence)
    .bind(node)
    .bind(input.generation)
    .bind(code)
    .bind(input.retryable)
    .bind(&result.0)
    .bind(result.1)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({"status": result.0, "next_attempt_at": result.1})),
    ))
}
