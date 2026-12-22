//! Two-phase removal: owner disables serving, then the node drains readers and
//! removes only its own registered object. No paths or bytes cross Server.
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
use uuid::Uuid;

use super::{admin::require_owner, nodes::authenticate_node, StorageState};
use crate::auth::{idempotency_key, local_peer, now_ms, AuthFailure};
use crate::operations::{audit, digest_of, replay_guard, respond, save_receipt};

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/admin/storage/objects/delete", post(request))
        .route("/v1/storage/deletions", post(poll))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DeleteInput {
    node_id: Uuid,
    object_key: String,
    size_bytes: i64,
    references: i64,
}

async fn request(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<DeleteInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.object_key.len() != 64
        || !input
            .object_key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || input.size_bytes <= 0
        || input.references < 0
    {
        return Err(AuthFailure::Validation);
    }
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let node = input.node_id.to_string();
    let target = format!("{node}/{}", input.object_key);
    let action = "storage_object_delete";
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Validation)?;
    let digest = digest_of(action, &target, &body)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_owner(&mut tx, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request_id,
        action,
        &target,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    // Do not race an acquisition on this node or an active intent for
    // any linked recording/release. Compare the exact reference count
    // presented to the owner, including content-addressed duplicates.
    let changed = sqlx::query(
        "UPDATE storage_objects AS o SET status = 'pending', verified_at = NULL
         WHERE o.node_id = ?1 AND o.object_key = ?2 AND o.size_bytes = ?3
           AND o.status IN ('ready', 'corrupt')
           AND EXISTS (SELECT 1 FROM storage_nodes n WHERE n.id = o.node_id
                       AND n.enabled = 1 AND n.revoked_at IS NULL)
           AND (SELECT count(*) FROM storage_audio_objects x
                WHERE x.node_id = o.node_id AND x.object_key = o.object_key)
             + (SELECT count(*) FROM storage_artwork_objects x
                WHERE x.node_id = o.node_id AND x.object_key = o.object_key)
             + (SELECT count(*) FROM background_artwork_objects x WHERE x.node_id = o.node_id AND x.object_key = o.object_key) = ?4
           AND NOT EXISTS (
               SELECT 1 FROM storage_jobs j WHERE j.status IN ('queued', 'running', 'retry')
               AND (j.node_id = o.node_id OR EXISTS (
                   SELECT 1 FROM storage_audio_objects x JOIN audio_assets a ON a.id = x.asset_id
                   WHERE x.node_id = o.node_id AND x.object_key = o.object_key
                   AND a.recording_id = j.recording_id
               ) OR EXISTS (
                   SELECT 1 FROM storage_artwork_objects x JOIN artwork_assets a ON a.id = x.asset_id
                   WHERE x.node_id = o.node_id AND x.object_key = o.object_key
                   AND a.release_id = j.release_id
               ))
           )",
    )
    .bind(&node)
    .bind(&input.object_key)
    .bind(input.size_bytes)
    .bind(input.references)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    sqlx::query(
        "INSERT INTO storage_deletions (id, node_id, object_key, requested_at)
         VALUES (?, ?, ?, ?)",
    )
    .bind(&request_id)
    .bind(&node)
    .bind(&input.object_key)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        &actor,
        action,
        "storage_object",
        &target,
        &request_id,
        now,
    )
    .await?;
    let response = json!({"changed": true});
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request_id,
        action,
        &target,
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Poll {
    generation: i64,
    completed_id: Option<Uuid>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Removal {
    id: String,
    object_key: String,
    size_bytes: i64,
    audio: bool,
    artwork: bool,
}

async fn poll(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Poll>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if let Some(id) = input.completed_id {
        let row: (String, Option<i64>) = sqlx::query_as(
            "SELECT object_key, completed_at FROM storage_deletions WHERE id = ? AND node_id = ?",
        )
        .bind(id.to_string())
        .bind(&node)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AuthFailure::SyncConflict)?;
        if row.1.is_none() {
            sqlx::query("DELETE FROM storage_audio_objects WHERE node_id = ? AND object_key = ?")
                .bind(&node)
                .bind(&row.0)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM storage_artwork_objects WHERE node_id = ? AND object_key = ?")
                .bind(&node)
                .bind(&row.0)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "DELETE FROM background_artwork_objects WHERE node_id = ? AND object_key = ?",
            )
            .bind(&node)
            .bind(&row.0)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE storage_objects SET status = 'missing', verified_at = ?, generation = ?
                 WHERE node_id = ? AND object_key = ?",
            )
            .bind(now)
            .bind(input.generation)
            .bind(&node)
            .bind(&row.0)
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE storage_deletions SET completed_at = ? WHERE id = ?")
                .bind(now)
                .bind(id.to_string())
                .execute(&mut *tx)
                .await?;
        }
    }
    let pending: Option<Removal> = sqlx::query_as(
        "SELECT d.id, o.object_key, o.size_bytes,
                EXISTS(SELECT 1 FROM storage_audio_objects a
                       WHERE a.node_id = o.node_id AND a.object_key = o.object_key) AS audio,
                (EXISTS(SELECT 1 FROM storage_artwork_objects a
                       WHERE a.node_id = o.node_id AND a.object_key = o.object_key) OR EXISTS(SELECT 1 FROM background_artwork_objects a
                       WHERE a.node_id = o.node_id AND a.object_key = o.object_key)) AS artwork
         FROM storage_deletions d JOIN storage_objects o
           ON o.node_id = d.node_id AND o.object_key = d.object_key
         WHERE d.node_id = ? AND d.completed_at IS NULL
         ORDER BY d.requested_at, d.id LIMIT 1",
    )
    .bind(&node)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"removal": pending}))))
}
