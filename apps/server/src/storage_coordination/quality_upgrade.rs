//! Independent, explicit quality-improvement work. Never use the exact-file
//! client upgrade profile for this: the selected source and digest are unknown.
use meowwave_native_music::{audio_provenance::MeasuredAudio, audio_quality::QualityBaseline};
use sqlx::{Sqlite, SqliteConnection, Transaction};

use super::StorageState;
use crate::auth::{local_peer, require_active, ActiveAccount, AuthFailure};
use crate::operations::respond;
use axum::{
    extract::{rejection::PathRejection, ConnectInfo, Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use serde::Serialize;
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use uuid::Uuid;

const PREFIX: &str = "improve:";

#[derive(sqlx::FromRow)]
struct Candidate {
    asset_id: String,
    digest: String,
    container: String,
    codec: String,
    bitrate: Option<i64>,
    sample_rate: Option<i64>,
    bit_depth: Option<i64>,
}

async fn ready(
    database: &mut SqliteConnection,
    recording: &str,
    id: Option<&str>,
) -> Result<Option<QualityBaseline>, AuthFailure> {
    let candidate: Option<Candidate> = sqlx::query_as(concat!(
        "WITH RECURSIVE linked(id) AS (
           SELECT ?1 UNION SELECT r.id FROM recordings r JOIN linked l ON r.merged_to=l.id
         )
         SELECT a.id AS asset_id,a.sha256 AS digest,a.container,a.codec,
           coalesce(m.bitrate,a.bitrate) AS bitrate,a.sample_rate,
           CASE WHEN json_valid(a.provenance)
             THEN json_extract(a.provenance,'$.measured_audio.bit_depth') END AS bit_depth
         FROM audio_assets a JOIN linked l ON l.id=a.recording_id
         JOIN storage_audio_objects x ON x.asset_id=a.id
         JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
         JOIN storage_nodes n ON n.id=o.node_id
         LEFT JOIN storage_audio_stream_measurements m ON m.asset_id=a.id
         WHERE (?2 IS NULL OR a.id=?2) AND ",
        include_str!("ready_audio.sql"),
        " ",
        include_str!("read_audio_order.sql")
    ))
    .bind(recording)
    .bind(id)
    .fetch_optional(database)
    .await?;
    Ok(candidate.and_then(|candidate| {
        let quality = MeasuredAudio {
            container: candidate.container,
            codec: candidate.codec,
            // A legacy aggregate bitrate is a conservative upper bound for
            // the OLD audio; the new candidate must provide stream evidence.
            bitrate: candidate.bitrate,
            sample_rate: candidate.sample_rate,
            bit_depth: candidate.bit_depth.and_then(|bits| u8::try_from(bits).ok()),
        }
        .validated()?;
        Some(QualityBaseline {
            asset_id: candidate.asset_id,
            digest: candidate.digest,
            quality,
        })
    }))
}

pub(super) async fn request(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op_id: Uuid,
    recording: &str,
    now: i64,
) -> Result<bool, AuthFailure> {
    let authorized: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM storage_authorized_audio WHERE recording_id=?)",
    )
    .bind(recording)
    .fetch_one(&mut *database)
    .await?;
    if !authorized {
        return Err(AuthFailure::SyncConflict);
    }
    let Some(baseline) = ready(database, recording, None).await? else {
        return Err(AuthFailure::SyncConflict);
    };
    let profile = format!("{PREFIX}{}", baseline.asset_id);
    let queued = sqlx::query(
        "INSERT INTO storage_jobs(id,recording_id,kind,quality_profile,priority,created_at)
         SELECT lower(hex(randomblob(16))),?1,'audio',?2,?3,?4
         WHERE EXISTS (SELECT 1 FROM storage_authorized_audio a WHERE a.recording_id=?1)
           AND NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id=?1
               AND j.status='cancelled' AND j.error_code='OWNER_CANCELLED')
           AND NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id=?1
               AND j.quality_profile LIKE 'improve:%' AND j.status IN ('queued','running','retry'))
         ON CONFLICT DO NOTHING",
    )
    .bind(recording)
    .bind(profile)
    .bind(super::PRIORITY_UPGRADE)
    .bind(now)
    .execute(&mut *database)
    .await?
    .rows_affected();
    let job: String = sqlx::query_scalar(
        "SELECT id FROM storage_jobs WHERE recording_id=? AND quality_profile LIKE 'improve:%'
           AND status IN ('queued','running','retry') ORDER BY created_at,id LIMIT 1",
    )
    .bind(recording)
    .fetch_optional(&mut *database)
    .await?
    .ok_or(AuthFailure::SyncConflict)?;
    sqlx::query(
        "INSERT INTO storage_improvement_requests(user_id,device_id,op_id,job_id)
         VALUES(?,?,?,?) ON CONFLICT(user_id,device_id,op_id) DO NOTHING",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(op_id.to_string())
    .bind(job)
    .execute(database)
    .await?;
    Ok(queued != 0)
}

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new().route("/v1/storage/improvements/{op_id}", get(status))
}

#[derive(sqlx::FromRow, Serialize)]
struct ImprovementStatus {
    status: String,
    error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
}

async fn status(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(op_id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    let account = require_active(&mut *tx, &headers).await?;
    let job: Option<ImprovementStatus> = sqlx::query_as(
        "SELECT j.status,j.error_code,p.provider,p.stage,p.bytes FROM storage_improvement_requests r
         JOIN storage_jobs j ON j.id=r.job_id
         LEFT JOIN storage_job_progress p ON p.job_id=j.id AND p.fence=j.fence AND j.status='running' AND j.lease_until>?4
         WHERE r.user_id=?1 AND r.device_id=?2 AND r.op_id=?3",
    )
    .bind(account.user_id)
    .bind(account.device_id)
    .bind(op_id.to_string())
    .bind(crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    // Unknown or another device's operation is indistinguishable from an
    // outbox request that has not reached Server yet.
    Ok(respond(StatusCode::OK, Some(json!({"job":job}))))
}

pub(super) async fn baseline_for(
    tx: &mut Transaction<'_, Sqlite>,
    recording: Option<&str>,
    profile: &str,
) -> Result<Option<QualityBaseline>, AuthFailure> {
    let Some(asset) = profile.strip_prefix(PREFIX) else {
        return Ok(None);
    };
    let recording = recording.ok_or(AuthFailure::Validation)?;
    ready(tx, recording, Some(asset))
        .await?
        .map(Some)
        .ok_or(AuthFailure::SyncConflict)
}

/// Terminal publication checks both the exact original baseline and the best
/// currently available ready copy, inside the existing fenced transaction.
/// The prior asset and its permissions are never deleted.
pub(super) async fn validate_publication(
    tx: &mut Transaction<'_, Sqlite>,
    recording: Option<&str>,
    profile: &str,
    digest: &str,
    candidate: Option<MeasuredAudio>,
) -> Result<(), AuthFailure> {
    let Some(baseline) = baseline_for(tx, recording, profile).await? else {
        return Ok(());
    };
    let candidate = candidate.ok_or(AuthFailure::Validation)?;
    let recording = recording.ok_or(AuthFailure::Validation)?;
    let best = ready(tx, recording, None)
        .await?
        .ok_or(AuthFailure::SyncConflict)?;
    if !baseline.accepts(digest, &candidate) || !best.accepts(digest, &candidate) {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(())
}

pub(super) async fn fence_missing(database: &mut SqliteConnection) -> Result<(), AuthFailure> {
    sqlx::query(concat!(
        "UPDATE storage_jobs AS j SET status='cancelled', error_code='DOWNLOAD_INTENT_INACTIVE',
            node_id=NULL, lease_generation=NULL, lease_until=NULL, next_attempt_at=0
         WHERE j.quality_profile LIKE 'improve:%'
           AND j.status IN ('queued','retry','running','failed')
           AND NOT EXISTS (
             WITH RECURSIVE linked(id) AS (
                SELECT j.recording_id UNION SELECT r.id FROM recordings r
                  JOIN linked l ON r.merged_to=l.id
             )
             SELECT 1 FROM audio_assets a JOIN linked l ON l.id=a.recording_id
             JOIN storage_audio_objects x ON x.asset_id=a.id
             JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
             JOIN storage_nodes n ON n.id=o.node_id
             WHERE j.quality_profile='improve:'||a.id AND ",
        include_str!("ready_audio.sql"),
        ")"
    ))
    .execute(database)
    .await?;
    Ok(())
}
