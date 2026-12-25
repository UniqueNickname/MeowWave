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
        "SELECT id, endpoint, generation, enabled, disk_total_bytes, disk_free_bytes,
            role, display_name, preferred, max_concurrent_jobs, capabilities,
            coalesce(enabled = 1 AND revoked_at IS NULL AND last_heartbeat > ?, 0) AS online
         FROM storage_nodes WHERE forgotten = 0 ORDER BY id LIMIT 250",
    )
    .bind(now - HEARTBEAT_TTL_MS)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let items: Vec<serde_json::Value> = nodes
        .into_iter()
        .map(|node| {
            let mut value = json!(node);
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NodeSettingsInput {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    preferred: Option<bool>,
    #[serde(default)]
    max_concurrent_jobs: Option<i64>,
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
    if input
        .display_name
        .as_deref()
        .is_some_and(|name| !valid_display_name(name))
        || input
            .max_concurrent_jobs
            .is_some_and(|max| !(1..=16).contains(&max))
    {
        return Err(AuthFailure::Validation);
    }
    let body = json!({
        "display_name": input.display_name,
        "preferred": input.preferred,
        "max_concurrent_jobs": input.max_concurrent_jobs,
    });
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
            display_name = coalesce(?, display_name),
            preferred = coalesce(?, preferred),
            max_concurrent_jobs = coalesce(?, max_concurrent_jobs)
         WHERE id = ? AND forgotten = 0",
    )
    .bind(input.display_name.as_deref())
    .bind(input.preferred.map(|preferred| preferred as i64))
    .bind(input.max_concurrent_jobs)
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
