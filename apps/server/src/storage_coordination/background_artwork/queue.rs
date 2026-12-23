//! Read-only view of demand-driven artwork jobs; no upload tickets, account
//! names, or paths are returned. Jobs are shared by original-image digest.
use super::{ok, StorageState};
use crate::auth::{authenticate, local_peer, now_ms, AuthFailure};
use axum::{
    extract::{ConnectInfo, State},
    http::HeaderMap,
    response::Response,
};
use meowwave_native_music::artwork_upload::GRANT_TTL_MS;
use serde::Serialize;
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};

#[derive(sqlx::FromRow, Serialize)]
struct QueueItem {
    source_digest: String,
    requested_at: i64,
    phase: String,
    #[serde(skip_serializing)]
    total: i64,
    #[serde(skip_serializing)]
    ready: i64,
    #[serde(skip_serializing)]
    active: i64,
}

pub(super) async fn list(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin().await?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }

    // Like the worker's claim query, only current-generation verified
    // objects on enabled and non-forgotten nodes count; a ready image on a
    // disconnected node does not masquerade as an upscaling job.
    let rows: Vec<QueueItem> = sqlx::query_as(
        "WITH objects AS (
            SELECT b.source_digest,b.variant,n.last_heartbeat
            FROM background_artwork_objects b
            JOIN storage_objects o ON o.node_id=b.node_id AND o.object_key=b.object_key
            JOIN storage_nodes n ON n.id=b.node_id
            WHERE o.status='ready' AND o.generation=n.generation AND n.enabled=1
              AND n.revoked_at IS NULL AND n.forgotten=0
              AND NOT EXISTS(SELECT 1 FROM storage_deletions d WHERE d.node_id=b.node_id AND d.object_key=b.object_key AND d.completed_at IS NULL)
         ), jobs AS (
            SELECT r.source_digest,r.requested_at,CASE
                WHEN EXISTS(SELECT 1 FROM objects b WHERE b.source_digest=r.source_digest AND b.variant='upscaled' AND b.last_heartbeat>?1) THEN 'ready'
                WHEN EXISTS(SELECT 1 FROM objects b WHERE b.source_digest=r.source_digest AND b.variant='upscaled') THEN 'storage_unavailable'
                WHEN EXISTS(SELECT 1 FROM objects b WHERE b.source_digest=r.source_digest AND b.variant='original' AND b.last_heartbeat>?1)
                    THEN CASE WHEN r.lease_until>?2 THEN 'processing' ELSE 'queued' END
                WHEN EXISTS(SELECT 1 FROM objects b WHERE b.source_digest=r.source_digest AND b.variant='original') THEN 'storage_unavailable'
                ELSE 'waiting_original'
            END AS phase
            FROM background_artwork_requests r WHERE ?3 OR r.requested_by=?4
         )
         SELECT source_digest,requested_at,phase,COUNT(*) OVER() AS total,
             SUM(phase='ready') OVER() AS ready,SUM(phase='processing') OVER() AS active
         FROM jobs
         ORDER BY CASE phase WHEN 'processing' THEN 0 WHEN 'queued' THEN 1 WHEN 'waiting_original' THEN 2 WHEN 'storage_unavailable' THEN 3 ELSE 4 END,
             requested_at DESC,source_digest LIMIT 100",
    )
    .bind(now - GRANT_TTL_MS)
    .bind(now)
    .bind(session.user.role == "admin")
    .bind(&session.user.id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let (total, ready, active) = rows
        .first()
        .map(|row| (row.total, row.ready, row.active))
        .unwrap_or_default();
    Ok(ok(json!({
        "total":total,"ready":ready,"active":active,"items":rows
    })))
}
