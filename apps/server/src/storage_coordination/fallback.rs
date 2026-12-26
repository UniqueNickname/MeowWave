//! Metadata-only grants for direct uploads of existing managed client audio.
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
use crate::auth::{authenticate, local_peer, now_ms, AuthFailure};
use crate::operations::respond;

const TTL_MS: i64 = 60_000;
pub(super) const PROVENANCE: &str = "configured authorized library; verified managed client copy";

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/fallback/next", post(next))
        .route("/v1/storage/jobs/fallback-claim", post(claim))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NextInput {
    after_job: String,
    unavailable_job: Option<String>,
    unavailable_reason: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Claims {
    scope: String,
    job_id: String,
    fence: i64,
    node_id: String,
    generation: i64,
    policy_revision: i64,
    user_id: String,
    device_id: String,
    session_id: String,
    expires_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placement: Option<serde_json::Value>,
}

#[derive(sqlx::FromRow)]
struct Candidate {
    job_id: String,
    recording_id: String,
    release_id: Option<String>,
    fence: i64,
    node_id: String,
    generation: i64,
    endpoint: String,
    policy_revision: i64,
    disk_budget_bytes: i64,
    quality_profile: String,
}

// Reuse the same eligibility check at grant issue and redemption. A failed
// historical job must not resurrect an owner cancellation or a deleted asset.
const CANDIDATES: &str = "
    WITH RECURSIVE available(id) AS (
        SELECT recording_id FROM device_availability
        WHERE user_id=?1 AND device_id=?2 AND state='available'
        UNION SELECT recording_id FROM storage_local_import_targets
        WHERE user_id=?1 AND device_id=?2
        UNION SELECT r.merged_to FROM recordings r JOIN available a ON a.id=r.id
        WHERE r.merged_to IS NOT NULL
    )
    , eligible(job_id,recording_id) AS (
        SELECT j.id,j.recording_id FROM storage_jobs j JOIN available a ON a.id=j.recording_id
        JOIN recordings r ON r.id=j.recording_id AND r.merged_to IS NULL
        JOIN storage_authorized_audio i ON i.recording_id=j.recording_id
        WHERE j.kind IN ('resolve','audio')
          AND ((j.quality_profile='original' AND NOT EXISTS (SELECT 1 FROM storage_local_import_targets t WHERE t.recording_id=j.recording_id))
               OR EXISTS (SELECT 1 FROM storage_local_import_targets t WHERE t.recording_id=j.recording_id
                          AND t.user_id=?1 AND t.device_id=?2
                          AND (j.quality_profile='original' OR j.quality_profile='upgrade:'||t.digest)))
        UNION ALL
        SELECT j.id,min(t.recording_id) FROM storage_jobs j
        JOIN storage_release_intents i ON i.release_id=j.release_id
        JOIN release_tracks t ON t.release_id=j.release_id
        JOIN available a ON a.id=t.recording_id
        WHERE j.kind='artwork' GROUP BY j.id
    )
    SELECT j.id AS job_id,e.recording_id,j.release_id,j.fence,n.id AS node_id,n.generation,
           n.endpoint,p.revision AS policy_revision,p.disk_budget_bytes,j.quality_profile
    FROM storage_jobs j JOIN eligible e ON e.job_id=j.id
    CROSS JOIN storage_nodes n CROSS JOIN storage_policy p
    WHERE (j.status='queued' OR (j.status IN ('retry','failed')
        AND j.error_code IN ('SOURCE_UNAVAILABLE','WAITING_FOR_SOURCE','INVALID_MEDIA','NETWORK',
                             'DISK_FULL','PERMISSION_DENIED','IO_ERROR','DATABASE_ERROR',
                             'INTERNAL','LEASE_EXPIRED')))
      AND j.next_attempt_at<=?3 AND n.enabled=1 AND n.revoked_at IS NULL
      AND NOT EXISTS (SELECT 1 FROM storage_client_upload_skips skip
          WHERE skip.job_id=j.id AND skip.device_id=?2 AND skip.until_ms>?3)
      AND n.role='builtin' AND n.forgotten=0 AND n.last_heartbeat>?4 AND n.disk_free_bytes>0
      AND (p.auto_fill_enabled=1 OR EXISTS (
          SELECT 1 FROM storage_batches b WHERE b.id=j.batch_id AND b.cancelled_at IS NULL
      ))
      AND (j.batch_id IS NULL OR EXISTS (
          SELECT 1 FROM storage_batches b WHERE b.id=j.batch_id AND b.cancelled_at IS NULL
      ))
      AND NOT EXISTS (SELECT 1 FROM storage_jobs k WHERE ((k.recording_id=j.recording_id AND k.kind IN ('resolve','audio') AND k.quality_profile=j.quality_profile)
            OR (k.release_id=j.release_id AND k.kind='artwork')) AND k.id<>j.id
          AND (k.status IN ('queued','running','retry')
               OR k.error_code='OWNER_CANCELLED'
               OR (k.created_at,k.id)>(j.created_at,j.id)))
      AND NOT EXISTS (SELECT 1 FROM audio_assets aa
          JOIN storage_audio_objects x ON x.asset_id=aa.id
          JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
          JOIN storage_nodes owner ON owner.id=o.node_id
          WHERE aa.recording_id=j.recording_id AND aa.verification_state='verified'
            AND (j.quality_profile='original' OR j.quality_profile='upgrade:'||aa.sha256)
            AND o.status='ready' AND owner.enabled=1 AND owner.revoked_at IS NULL)
      AND NOT EXISTS (SELECT 1 FROM storage_deletions d JOIN audio_assets aa ON aa.sha256=d.object_key
          WHERE aa.recording_id=j.recording_id AND
              (d.completed_at IS NULL OR d.requested_at>=j.created_at))
      AND NOT EXISTS (SELECT 1 FROM artwork_assets aa
          JOIN storage_artwork_objects x ON x.asset_id=aa.id
          JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
          JOIN storage_nodes owner ON owner.id=o.node_id
          WHERE aa.release_id=j.release_id AND o.status='ready'
            AND owner.enabled=1 AND owner.revoked_at IS NULL)
      AND NOT EXISTS (SELECT 1 FROM storage_deletions d JOIN artwork_assets aa ON aa.sha256=d.object_key
          WHERE aa.release_id=j.release_id AND
              (d.completed_at IS NULL OR d.requested_at>=j.created_at))
      AND NOT EXISTS (SELECT 1 FROM storage_deletions d WHERE d.node_id=n.id AND d.completed_at IS NULL)
      AND (SELECT count(*) FROM storage_jobs WHERE status='running')<p.max_concurrent_jobs
      AND (CASE WHEN ?5 IS NULL THEN j.id>?6 ELSE j.id=?5 AND n.id=?6 END)
    ORDER BY j.id,n.id LIMIT 1";

fn valid_job(value: &str) -> bool {
    value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

async fn next(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<NextInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !valid_job(&input.after_job)
        || input
            .unavailable_job
            .as_deref()
            .is_some_and(|id| id.is_empty() || !valid_job(id))
        || input.unavailable_reason.as_deref().is_some_and(|reason| {
            input.unavailable_job.is_none() || !super::client_priority::valid_reason(reason)
        })
    {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    super::client_priority::observe(
        &mut tx,
        &session.device_id,
        now,
        input.unavailable_job.as_deref(),
        input.unavailable_reason.as_deref(),
    )
    .await?;
    let candidate: Option<Candidate> = sqlx::query_as(CANDIDATES)
        .bind(&session.user.id)
        .bind(&session.device_id)
        .bind(now)
        .bind(now - TTL_MS)
        .bind(None::<String>)
        .bind(&input.after_job)
        .fetch_optional(&mut *tx)
        .await?;
    let placement = match candidate
        .as_ref()
        .and_then(|item| item.release_id.as_deref())
    {
        Some(release) => Some(super::complete::local_artwork::location(&mut tx, release).await?),
        None => None,
    };
    tx.commit().await?;
    let Some(candidate) = candidate else {
        return Ok(respond(StatusCode::OK, Some(json!({"grant":null}))));
    };
    let claims = Claims {
        scope: if candidate.release_id.is_some() {
            "artwork:fallback"
        } else {
            "audio:fallback"
        }
        .into(),
        job_id: candidate.job_id,
        fence: candidate.fence,
        node_id: candidate.node_id,
        generation: candidate.generation,
        policy_revision: candidate.policy_revision,
        user_id: session.user.id,
        device_id: session.device_id,
        session_id: session.session_id,
        expires_at_ms: now + TTL_MS,
        placement,
    };
    let payload = serde_json::to_vec(&claims).map_err(|_| AuthFailure::Unavailable)?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({"grant":{
            "job_id":claims.job_id,"recording_id":candidate.recording_id,"release_id":candidate.release_id,
            "endpoint":candidate.endpoint,"ticket":state.grant.sign_storage(&payload)
        }})),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimInput {
    generation: i64,
    ticket: String,
    digest: String,
    size_bytes: i64,
    duration_ms: i64,
}

async fn claim(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<ClaimInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.ticket.len() > 4096
        || !super::client_priority::valid_media(&input.digest, input.size_bytes, input.duration_ms)
    {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let payload = state
        .grant
        .verify_storage(&input.ticket)
        .ok_or(AuthFailure::Forbidden)?;
    let claims: Claims = serde_json::from_slice(&payload).map_err(|_| AuthFailure::Forbidden)?;
    if !matches!(claims.scope.as_str(), "audio:fallback" | "artwork:fallback")
        || claims.node_id != node
        || claims.generation != input.generation
        || claims.expires_at_ms <= now
        || claims.expires_at_ms > now + TTL_MS
    {
        return Err(AuthFailure::Forbidden);
    }
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
         JOIN devices d ON d.id=s.device_id AND d.user_id=s.user_id
         WHERE s.id=? AND s.user_id=? AND s.device_id=? AND s.revoked_at IS NULL
           AND s.expires_at>? AND s.access_expires_at>? AND d.revoked_at IS NULL AND u.status='active')",
    )
    .bind(&claims.session_id)
    .bind(&claims.user_id)
    .bind(&claims.device_id)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    if !active {
        return Err(AuthFailure::Forbidden);
    }
    let candidate: Candidate = sqlx::query_as(CANDIDATES)
        .bind(&claims.user_id)
        .bind(&claims.device_id)
        .bind(now)
        .bind(now - TTL_MS)
        .bind(&claims.job_id)
        .bind(&node)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AuthFailure::SyncConflict)?;
    let artwork = candidate.release_id.is_some();
    if artwork != (claims.scope == "artwork:fallback")
        || artwork != (input.duration_ms == 0)
        || candidate.fence != claims.fence
        || candidate.generation != claims.generation
        || candidate.policy_revision != claims.policy_revision
    {
        return Err(AuthFailure::SyncConflict);
    }
    if !artwork {
        if candidate.quality_profile != "original"
            && candidate.quality_profile != format!("upgrade:{}", input.digest)
        {
            return Err(AuthFailure::SyncConflict);
        }
        let permitted: bool = sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM storage_local_import_targets WHERE recording_id=?1)
                 OR EXISTS (SELECT 1 FROM storage_local_import_targets WHERE recording_id=?1
                            AND user_id=?2 AND device_id=?3 AND digest=?4)",
        )
        .bind(&candidate.recording_id)
        .bind(&claims.user_id)
        .bind(&claims.device_id)
        .bind(&input.digest)
        .fetch_one(&mut *tx)
        .await?;
        if !permitted {
            return Err(AuthFailure::SyncConflict);
        }
    }
    // Prefer a local copy before any external attempt, or recover an old
    // failure. Do not consume an external attempt; the fence invalidates grants.
    let fence: i64 = sqlx::query_scalar(
        "UPDATE storage_jobs SET status='running', fence=fence+1,
         node_id=?1,lease_generation=?2,lease_until=?3,
         error_code='SOURCE_UNAVAILABLE',history_hidden=0
         WHERE id=?4 AND fence=?5 RETURNING fence",
    )
    .bind(&node)
    .bind(input.generation)
    .bind(now + TTL_MS)
    .bind(&candidate.job_id)
    .bind(claims.fence)
    .fetch_one(&mut *tx)
    .await?;
    let asserted_origin = super::provenance::claim_origin(&headers, artwork, now);
    let local_file =
        super::provenance::claim_local_file(&headers, artwork) && asserted_origin.is_none();
    let import_label = super::provenance::claim_import_label(&headers, local_file);
    sqlx::query(
        "INSERT INTO storage_client_upload_leases (job_id,fence,digest,size_bytes,duration_ms,audio_origin,local_file,import_label,import_label_user_id)
         VALUES (?,?,?,?,?,?,?,?,?) ON CONFLICT(job_id) DO UPDATE SET fence=excluded.fence,
         digest=excluded.digest,size_bytes=excluded.size_bytes,duration_ms=excluded.duration_ms,
         audio_origin=excluded.audio_origin,local_file=excluded.local_file,
         import_label=CASE WHEN storage_client_upload_leases.digest=excluded.digest
            AND storage_client_upload_leases.size_bytes=excluded.size_bytes
            AND storage_client_upload_leases.import_label_user_id=excluded.import_label_user_id
            THEN coalesce(storage_client_upload_leases.import_label,excluded.import_label)
            ELSE excluded.import_label END,
         import_label_user_id=excluded.import_label_user_id",
    )
    .bind(&candidate.job_id)
    .bind(fence)
    .bind(&input.digest)
    .bind(input.size_bytes)
    // Artwork has no duration. The existing positive-duration lease column
    // uses 1 as a sentinel for artwork jobs (whose kind is separately fenced).
    .bind(input.duration_ms.max(1))
    .bind(asserted_origin)
    .bind(local_file)
    .bind(import_label)
    .bind(local_file.then_some(claims.user_id.as_str()))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "job_id":candidate.job_id,"fence":fence,"policy_revision":candidate.policy_revision,
            "disk_budget_bytes":candidate.disk_budget_bytes
        })),
    ))
}

pub(super) async fn valid_audio_source(
    tx: &mut Transaction<'_, Sqlite>,
    recording: &str,
    source_id: Option<&str>,
    duration: Option<i64>,
    measured: i64,
    client_fallback: bool,
) -> Result<bool, AuthFailure> {
    if source_id.is_none() {
        return Ok(client_fallback
            && duration.is_some_and(|expected| {
                (1..=1_205_000).contains(&expected) && expected.abs_diff(measured) <= 5000
            }));
    }
    let source: Option<(Option<i64>,)> = sqlx::query_as(
        "WITH RECURSIVE linked(id) AS (
             SELECT ?1 UNION SELECT r.id FROM recordings r JOIN linked ON r.merged_to=linked.id
         )
         SELECT o.duration_ms FROM recording_sources s JOIN linked ON linked.id=s.recording_id
         LEFT JOIN storage_source_observations o ON o.source_id=s.id
         WHERE (?2 IS NULL OR s.id=?2)
         ORDER BY o.observed_at DESC,s.id LIMIT 1",
    )
    .bind(recording)
    .bind(source_id)
    .fetch_optional(&mut **tx)
    .await?;
    if source.is_none() {
        return Ok(false);
    }
    Ok(duration
        .or(source.and_then(|(observed,)| observed))
        .is_some_and(|expected| {
            (1..=1_205_000).contains(&expected) && expected.abs_diff(measured) <= 5000
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_cannot_include_paths_or_unbounded_values() {
        assert!(valid_job(""));
        assert!(valid_job("job-123"));
        assert!(!valid_job("../job"));
        assert!(!valid_job(&"a".repeat(65)));
    }
}
