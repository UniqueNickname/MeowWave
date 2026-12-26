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
             status = CASE WHEN waiting_for_source=1 THEN 'retry' WHEN attempt >= ?1 THEN 'failed' ELSE 'retry' END,
             next_attempt_at = ?2 + min(300000, 1000 * (1 << min(attempt, 8)))
                               + abs(random() % 1000),
             error_code = CASE WHEN waiting_for_source=1 THEN 'WAITING_FOR_SOURCE'
                               WHEN error_code = 'SOURCE_UNAVAILABLE' THEN error_code ELSE 'LEASE_EXPIRED' END,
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
    let job: Option<Job> =
        if deleting || running >= gate.max_concurrent_jobs || node_running >= node_limit {
            None
        } else {
            use meowwave_native_music::provider_registry::{
                central::{SourceOperation, SourceSurface},
                REGISTRY,
            };
            let policy = crate::source_policy::for_surface(tx, SourceSurface::Storage).await?;
            let sources: Vec<_> = REGISTRY
                .iter()
                .filter_map(|definition| definition.source)
                .filter(|provider| policy.allows(SourceOperation::Download, (*provider).into()))
                .map(|provider| provider.as_str())
                .collect();
            sqlx::query_as(include_str!("claim_job.sql"))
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
                .bind(serde_json::to_string(&sources).map_err(|_| AuthFailure::Unavailable)?)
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
           AND (recording_id IS NULL OR quality_profile='playback' OR EXISTS (SELECT 1 FROM storage_authorized_audio a
               WHERE a.recording_id=storage_jobs.recording_id))
           AND (?7 OR quality_profile='playback' OR EXISTS (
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
    WaitingForSource,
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
    MonochromeAuthRequired,
    Internal,
}

impl FailureCode {
    fn as_str(&self) -> &'static str {
        match self {
            Self::SourceUnavailable => "SOURCE_UNAVAILABLE",
            Self::WaitingForSource => "WAITING_FOR_SOURCE",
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
            Self::MonochromeAuthRequired => "MONOCHROME_AUTH_REQUIRED",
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
    // A worker reports an exhausted search, not authority to disable an
    // arbitrary task. Recheck exact intent and linked descriptors at the fence.
    // Legacy generic source-unavailable reports get their bounded attempts,
    // then wait if no descriptor exists; network failures retain backoff.
    // A client upload lease preserves an already parked intent if it fails.
    let park: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM storage_jobs j WHERE j.id=?1
           AND j.kind IN ('resolve','audio') AND j.quality_profile='original'
           AND j.manual_youtube_id IS NULL AND (
             j.waiting_for_source=1 OR ((?2 OR (?3 AND j.attempt>=?4)) AND NOT EXISTS (
               WITH RECURSIVE linked(id) AS (
                 SELECT j.recording_id UNION SELECT r.id FROM recordings r
                 JOIN linked l ON r.merged_to=l.id
               )
               SELECT 1 FROM recording_sources s JOIN linked l ON l.id=s.recording_id
               WHERE j.source_preferences IS NULL OR EXISTS (SELECT 1 FROM json_each(j.source_preferences) pref WHERE pref.value=s.provider)
             ))
           ))",
    )
    .bind(&input.job_id)
    .bind(code == "WAITING_FOR_SOURCE")
    .bind(code == "SOURCE_UNAVAILABLE")
    .bind(MAX_ATTEMPTS)
    .fetch_one(&mut *tx)
    .await?;
    let result: (String, i64) = sqlx::query_as(
        "UPDATE storage_jobs SET
             status = CASE WHEN ?9 OR (?1 AND attempt < ?2) THEN 'retry' ELSE 'failed' END,
             next_attempt_at = CASE WHEN ?9 AND waiting_for_source=0 THEN 0
                 ELSE ?3 + min(300000, 1000 * (1 << min(attempt, 8))) + abs(random() % 1000) END,
             attempt=CASE WHEN ?9 THEN 0 ELSE attempt END,
             waiting_for_source=?9,
             error_code = CASE WHEN ?9 THEN 'WAITING_FOR_SOURCE'
                 WHEN ?4='WAITING_FOR_SOURCE' THEN 'SOURCE_UNAVAILABLE' ELSE ?4 END,
             node_id = NULL, lease_until = NULL, lease_generation = NULL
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
    .bind(park)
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
