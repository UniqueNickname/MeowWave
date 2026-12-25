//! Ephemeral playback demand and cache membership, never collection intent.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::{Sqlite, SqliteConnection, Transaction};
use uuid::Uuid;

use super::{nodes::authenticate_node, StorageState};
use crate::{
    auth::{local_peer, now_ms, AuthFailure, Session},
    operations::respond,
};

pub(super) const PROFILE: &str = "playback";
const REQUEST_TTL: i64 = 60_000;

#[derive(sqlx::FromRow, serde::Serialize)]
pub(super) struct CachePolicy {
    pub(super) limit_bytes: i64,
    pub(super) ttl_ms: i64,
}

pub(super) async fn policy(db: &mut SqliteConnection) -> Result<CachePolicy, AuthFailure> {
    Ok(
        sqlx::query_as("SELECT limit_bytes,ttl_ms FROM storage_cache_policy WHERE singleton=1")
            .fetch_one(db)
            .await?,
    )
}

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new().route("/v1/storage/cache/evict", post(evict))
}

pub(super) async fn request(
    state: &StorageState,
    tx: &mut Transaction<'_, Sqlite>,
    session: &Session,
    id: Uuid,
    now: i64,
    prefetch: bool,
) -> Result<(Option<serde_json::Value>, bool, Option<String>), AuthFailure> {
    let Some(recording): Option<String> = sqlx::query_scalar(
        "WITH RECURSIVE linked(id,merged_to) AS (
         SELECT id,merged_to FROM recordings WHERE id=?1
         UNION SELECT r.id,r.merged_to FROM recordings r JOIN linked l ON r.id=l.merged_to
         ) SELECT id FROM linked WHERE merged_to IS NULL",
    )
    .bind(id.to_string())
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok((None, false, None));
    };
    sqlx::query(
        "INSERT INTO storage_online_requests(device_id,position,recording_id,last_seen) VALUES(?,?,?,?)
         ON CONFLICT(device_id,position) DO UPDATE SET recording_id=excluded.recording_id,last_seen=excluded.last_seen")
        .bind(&session.device_id).bind(i64::from(prefetch)).bind(&recording).bind(now).execute(&mut **tx).await?;
    let cache_policy = policy(tx).await?;
    let grant =
        super::read::cache_grant(state, tx, session, &recording, now, cache_policy.ttl_ms).await?;
    if grant.is_none() && cache_policy.limit_bytes > 0 {
        enqueue(tx, &recording, now, if prefetch { 80 } else { 100 }).await?;
    }
    let pending = grant.is_none()
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM storage_jobs j WHERE j.recording_id=?1
          AND j.kind IN ('resolve','audio') AND j.status IN ('queued','retry','running')
          AND (j.quality_profile='original' OR j.quality_profile='playback'))",
        )
        .bind(&recording)
        .fetch_one(&mut **tx)
        .await?;
    let error = if grant.is_none() {
        sqlx::query_scalar(
            "SELECT error_code FROM storage_jobs WHERE recording_id=? AND kind IN ('resolve','audio')
             AND quality_profile IN ('original','playback') AND status IN ('failed','retry')
             AND error_code IS NOT NULL AND created_at>=? ORDER BY created_at DESC,id DESC LIMIT 1",
        )
        .bind(&recording).bind(now - REQUEST_TTL).fetch_optional(&mut **tx).await?
    } else {
        None
    };
    Ok((grant, pending, error))
}

async fn enqueue(
    tx: &mut Transaction<'_, Sqlite>,
    recording: &str,
    now: i64,
    priority: i64,
) -> Result<(), AuthFailure> {
    // Permanent demand wins. It must not be reclassified as ephemeral.
    // Retry an expired/cancelled request, but do not spin on terminal failure
    // while the same live demand is polling.
    sqlx::query(
        "INSERT INTO storage_jobs(id,recording_id,kind,quality_profile,priority,created_at)
         SELECT lower(hex(randomblob(16))),?1,'resolve','playback',?3,?2
         WHERE NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id=?1
           AND j.kind IN ('resolve','audio') AND j.status IN ('queued','retry','running')
           AND (j.quality_profile='playback' OR (j.quality_profile='original' AND (j.status='running' OR (SELECT auto_fill_enabled FROM storage_policy WHERE singleton=1)=1 OR EXISTS(SELECT 1 FROM storage_batches b WHERE b.id=j.batch_id AND b.cancelled_at IS NULL)))))
         AND NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id=?1
           AND j.quality_profile='playback' AND ((j.status='failed' AND j.created_at>?2-60000) OR (j.status='cancelled' AND j.error_code='CACHE_REQUEST_CANCELLED' AND j.next_attempt_at>?2)))",
    )
    .bind(recording)
    .bind(now)
    .bind(priority)
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE storage_jobs SET priority=max(priority,?2) WHERE recording_id=?1 AND quality_profile='playback' AND status IN ('queued','retry')")
        .bind(recording).bind(priority).execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn fence_expired(db: &mut SqliteConnection, now: i64) -> Result<(), AuthFailure> {
    sqlx::query(
        "UPDATE storage_jobs AS j SET status='cancelled',error_code='DOWNLOAD_INTENT_INACTIVE',
         node_id=NULL,lease_generation=NULL,lease_until=NULL,next_attempt_at=0
         WHERE j.quality_profile='playback' AND j.status IN ('queued','retry','running')
         AND (NOT EXISTS (SELECT 1 FROM storage_online_requests p
           JOIN devices d ON d.id=p.device_id JOIN users u ON u.id=d.user_id
           WHERE p.recording_id=j.recording_id AND p.last_seen>?1
             AND d.revoked_at IS NULL AND u.status='active')
           OR (SELECT limit_bytes FROM storage_cache_policy WHERE singleton=1)=0)",
    )
    .bind(now - REQUEST_TTL)
    .execute(&mut *db)
    .await?;
    sqlx::query("DELETE FROM storage_online_requests WHERE last_seen<=?")
        .bind(now - REQUEST_TTL)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Evict {
    generation: i64,
    digest: String,
    #[serde(default)]
    missing: bool,
}

async fn evict(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Evict>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.digest.len() != 64
        || !input
            .digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let protected: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM storage_cache_entries c WHERE node_id=?1 AND digest=?2
         AND (protected_until>?3 OR EXISTS (SELECT 1 FROM storage_online_requests p
           WHERE p.recording_id=c.recording_id AND p.last_seen>?3-60000)))",
    )
    .bind(&node)
    .bind(&input.digest)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    if !protected || input.missing {
        sqlx::query("DELETE FROM storage_cache_entries WHERE node_id=? AND digest=?")
            .bind(node)
            .bind(&input.digest)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({"evicted":!protected || input.missing})),
    ))
}

#[derive(sqlx::FromRow, serde::Serialize)]
pub(super) struct Promotion {
    pub(super) digest: String,
    pub(super) size_bytes: i64,
    pub(super) source_id: String,
    pub(super) duration_ms: i64,
}
pub(super) async fn promotion(
    tx: &mut Transaction<'_, Sqlite>,
    recording: Option<&str>,
    node: &str,
    now: i64,
) -> Result<Option<Promotion>, AuthFailure> {
    let Some(recording) = recording else {
        return Ok(None);
    };
    Ok(sqlx::query_as(
        "SELECT digest,size_bytes,source_id,duration_ms FROM storage_cache_entries c
         JOIN storage_nodes n ON n.id=c.node_id WHERE c.recording_id=?1 AND c.node_id=?2
           AND c.generation=n.generation AND c.expires_at>?3
         ORDER BY c.last_accessed_at DESC,c.id LIMIT 1",
    )
    .bind(recording)
    .bind(node)
    .bind(now)
    .fetch_optional(&mut **tx)
    .await?)
}
