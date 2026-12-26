//! Owner-facing node administration: the registry list and the node settings
//! mutation (display name, preference, per-node parallelism).
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, Path, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    admin::require_owner,
    nodes::{valid_display_name, HEARTBEAT_TTL_MS},
    StorageState,
};
use crate::auth::{idempotency_key, local_peer, now_ms, AuthFailure};
use crate::operations::{audit, digest_of, replay_guard, respond, save_receipt};

#[derive(Serialize, sqlx::FromRow)]
struct Node {
    id: String,
    endpoint: String,
    generation: i64,
    online: bool,
    enabled: bool,
    disk_total_bytes: Option<i64>,
    disk_free_bytes: Option<i64>,
    role: String,
    display_name: Option<String>,
    preferred: bool,
    max_concurrent_jobs: Option<i64>,
    capabilities: Option<String>,
    last_heartbeat: Option<i64>,
    active_jobs: i64,
    active_job_details: String,
    free_slots: i64,
    last_error_code: Option<String>,
}

pub(super) async fn list(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin().await?;
    require_owner(&mut tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let nodes: Vec<Node> = sqlx::query_as(
        "WITH live_jobs AS (
            SELECT j.node_id, count(*) AS active_jobs,
                json_group_array(json_object(
                    'id', j.id, 'kind', j.kind, 'title', coalesce(r.title, a.title, j.id)
                )) AS active_job_details
            FROM storage_jobs j
            JOIN storage_nodes n ON n.id = j.node_id
            LEFT JOIN recordings r ON r.id = j.recording_id
            LEFT JOIN releases a ON a.id = j.release_id
            WHERE j.status = 'running' AND j.lease_until > ?1
              AND j.lease_generation = n.generation
              AND n.enabled = 1 AND n.revoked_at IS NULL AND n.forgotten = 0
            GROUP BY j.node_id
         ), queue_load AS (
            SELECT coalesce(sum(active_jobs), 0) AS running FROM live_jobs
         )
         SELECT n.id, n.endpoint, n.generation, n.enabled, n.disk_total_bytes, n.disk_free_bytes,
            n.role, n.display_name, n.preferred, n.max_concurrent_jobs, n.capabilities,
            n.last_heartbeat,
            coalesce(n.enabled = 1 AND n.revoked_at IS NULL
                     AND n.last_heartbeat > ?2, 0) AS online,
            coalesce(l.active_jobs, 0) AS active_jobs,
            coalesce(l.active_job_details, '[]') AS active_job_details,
            CASE WHEN n.enabled = 1 AND n.revoked_at IS NULL AND n.last_heartbeat > ?2
                AND n.disk_free_bytes > 0 AND NOT EXISTS (
                    SELECT 1 FROM storage_deletions d WHERE d.node_id = n.id
                    AND d.completed_at IS NULL
                ) THEN max(0, min(p.max_concurrent_jobs - q.running,
                    min(p.max_concurrent_jobs, coalesce(n.max_concurrent_jobs, p.max_concurrent_jobs))
                    - coalesce(l.active_jobs, 0)))
                ELSE 0 END AS free_slots,
            (SELECT j.error_code FROM storage_job_reports r
                JOIN storage_visible_jobs j ON j.id=r.job_id AND j.fence=r.fence
                WHERE r.node_id=n.id AND r.generation=n.generation
                  AND j.status IN ('failed','retry') AND j.waiting_for_source=0
                  AND j.error_code IS NOT NULL
                ORDER BY r.rowid DESC LIMIT 1) AS last_error_code
         FROM storage_nodes n CROSS JOIN storage_policy p CROSS JOIN queue_load q
         LEFT JOIN live_jobs l ON l.node_id = n.id
         WHERE n.forgotten = 0 AND p.singleton = 1 ORDER BY n.id LIMIT 250",
    )
    .bind(now)
    .bind(now - HEARTBEAT_TTL_MS)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let items: Vec<serde_json::Value> = nodes
        .into_iter()
        .map(|node| {
            let mut value = json!(node);
            if let Some(text) = value
                .get("active_job_details")
                .and_then(serde_json::Value::as_str)
            {
                value["active_job_details"] = serde_json::from_str(text).unwrap_or(json!([]));
            }
            if let Some(text) = value
                .get("capabilities")
                .and_then(serde_json::Value::as_str)
            {
                value["capabilities"] =
                    serde_json::from_str(text).unwrap_or(serde_json::Value::Null);
            }
            value
        })
        .collect();
    Ok(respond(StatusCode::OK, Some(json!({"items": items}))))
}

// Missing fields use the outer None; explicit null is Some(None).
fn present_nullable<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NodeSettingsInput {
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    display_name: Option<Option<String>>,
    #[serde(default)]
    preferred: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    max_concurrent_jobs: Option<Option<i64>>,
}

pub(super) async fn update_node(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<NodeSettingsInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(node) = path.map_err(|_| AuthFailure::Validation)?;
    let node = node.to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let display_name = input.display_name.as_ref().and_then(Option::as_deref);
    let max_concurrent_jobs = input.max_concurrent_jobs.flatten();
    if display_name.is_some_and(|name| !valid_display_name(name))
        || max_concurrent_jobs.is_some_and(|max| !(1..=16).contains(&max))
    {
        return Err(AuthFailure::Validation);
    }
    // Preserve omission versus null in the idempotency digest, too.
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_owner(&mut tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let action = "storage_node_update";
    let digest = digest_of(action, &node, &body)?;
    if let Some((status, _)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request_id,
        action,
        &node,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, None));
    }
    let changed = sqlx::query(
        "UPDATE storage_nodes SET
            display_name = CASE WHEN ? THEN ? ELSE display_name END,
            preferred = coalesce(?, preferred),
            max_concurrent_jobs = CASE WHEN ? THEN ? ELSE max_concurrent_jobs END
         WHERE id = ? AND forgotten = 0",
    )
    .bind(input.display_name.is_some())
    .bind(display_name)
    .bind(input.preferred.map(|preferred| preferred as i64))
    .bind(input.max_concurrent_jobs.is_some())
    .bind(max_concurrent_jobs)
    .bind(&node)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    audit(
        &mut tx,
        &actor,
        action,
        "storage_node",
        &node,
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
        &node,
        &digest,
        &body,
        StatusCode::NO_CONTENT,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::NO_CONTENT, None))
}
