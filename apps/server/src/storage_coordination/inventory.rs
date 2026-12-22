//! Reconcile known objects only; never turn unregistered bytes into assets.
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

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new().route("/v1/storage/inventory", post(reconcile))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    generation: i64,
    after: Option<String>,
    observations: Vec<Observation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    object_key: String,
    size_bytes: i64,
    status: String,
    observed_at: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Object {
    object_key: String,
    size_bytes: i64,
    audio: bool,
    artwork: bool,
    verified_at: Option<i64>,
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

async fn enqueue_repair(
    tx: &mut Transaction<'_, Sqlite>,
    node: &str,
    key: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    // This is independent repair of an already verified shared object.
    sqlx::query(
        "INSERT INTO storage_recording_intents
         SELECT a.recording_id, ?3 FROM storage_audio_objects x
         JOIN audio_assets a ON a.id=x.asset_id
         JOIN recordings r ON r.id=a.recording_id
         WHERE x.node_id=?1 AND x.object_key=?2 AND r.merged_to IS NULL
           AND a.verification_state='verified'
           AND NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id=a.recording_id
             AND j.status='cancelled' AND j.error_code='OWNER_CANCELLED')
           AND NOT EXISTS (
             SELECT 1 FROM audio_assets b JOIN storage_audio_objects z ON z.asset_id=b.id
             JOIN storage_objects o ON o.node_id=z.node_id AND o.object_key=z.object_key
             JOIN storage_nodes n ON n.id=o.node_id
             WHERE n.enabled=1 AND n.revoked_at IS NULL AND b.recording_id=a.recording_id
             AND o.status='ready' AND b.verification_state='verified'
           )
         ON CONFLICT(recording_id) DO NOTHING",
    )
    .bind(node)
    .bind(key)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO storage_jobs (id, recording_id, kind, created_at)
         SELECT lower(hex(randomblob(16))), a.recording_id, 'resolve', ?3
         FROM storage_audio_objects x JOIN audio_assets a ON a.id = x.asset_id
         JOIN recordings r ON r.id = a.recording_id
         WHERE x.node_id = ?1 AND x.object_key = ?2 AND r.merged_to IS NULL
         AND a.verification_state = 'verified'
         AND NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id = a.recording_id
             AND j.status = 'cancelled' AND j.error_code = 'OWNER_CANCELLED')
         AND NOT EXISTS (
             SELECT 1 FROM storage_jobs j WHERE j.recording_id = a.recording_id
             AND j.kind IN ('resolve', 'audio') AND j.status IN ('queued', 'running', 'retry')
         )
         AND NOT EXISTS (
             SELECT 1 FROM audio_assets b JOIN storage_audio_objects z ON z.asset_id = b.id
             JOIN storage_objects o ON o.node_id = z.node_id AND o.object_key = z.object_key
             JOIN storage_nodes n ON n.id = o.node_id
             WHERE n.enabled = 1 AND n.revoked_at IS NULL AND b.recording_id = a.recording_id AND o.status = 'ready'
             AND b.verification_state = 'verified'
         )
         ON CONFLICT DO NOTHING",
    )
    .bind(node)
    .bind(key)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO storage_jobs (id, release_id, kind, created_at)
         SELECT lower(hex(randomblob(16))), a.release_id, 'artwork', ?3
         FROM storage_artwork_objects x JOIN artwork_assets a ON a.id = x.asset_id
         WHERE x.node_id = ?1 AND x.object_key = ?2 AND a.release_id IS NOT NULL
         AND NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.release_id = a.release_id
             AND j.status = 'cancelled' AND j.error_code = 'OWNER_CANCELLED')
         AND NOT EXISTS (
             SELECT 1 FROM storage_jobs j WHERE j.release_id = a.release_id
             AND j.kind = 'artwork' AND j.status IN ('queued', 'running', 'retry')
         )
         AND NOT EXISTS (
             SELECT 1 FROM artwork_assets b JOIN storage_artwork_objects z ON z.asset_id = b.id
             JOIN storage_objects o ON o.node_id = z.node_id AND o.object_key = z.object_key
             JOIN storage_nodes n ON n.id = o.node_id
             WHERE n.enabled = 1 AND n.revoked_at IS NULL AND b.release_id = a.release_id AND o.status = 'ready'
         )
         ON CONFLICT DO NOTHING",
    )
    .bind(node)
    .bind(key)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn reconcile(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.observations.len() > 8
        || input.after.as_ref().is_some_and(|key| !valid_digest(key))
        || input.observations.iter().any(|item| {
            !valid_digest(&item.object_key)
                || item.size_bytes <= 0
                || !matches!(item.status.as_str(), "ready" | "missing" | "corrupt")
        })
    {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    for item in input.observations {
        let changed = sqlx::query(
            "UPDATE storage_objects
             SET status = ?1, generation = ?2, verified_at = ?3
             WHERE node_id = ?4 AND object_key = ?5 AND size_bytes = ?6
               AND verified_at IS ?7
               AND NOT EXISTS (SELECT 1 FROM storage_deletions d
                   WHERE d.node_id = ?4 AND d.object_key = ?5 AND d.completed_at IS NULL)
               AND (?1 <> 'ready' OR EXISTS (
                   SELECT 1 FROM storage_audio_objects a WHERE a.node_id = ?4 AND a.object_key = ?5
               ) OR EXISTS (
                   SELECT 1 FROM storage_artwork_objects a WHERE a.node_id = ?4 AND a.object_key = ?5
               ) OR EXISTS (SELECT 1 FROM background_artwork_objects a WHERE a.node_id = ?4 AND a.object_key = ?5))
               AND (status <> ?1 OR generation <> ?2)",
        )
        .bind(&item.status)
        .bind(input.generation)
        .bind(now)
        .bind(&node)
        .bind(&item.object_key)
        .bind(item.size_bytes)
        .bind(item.observed_at)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed != 0 && item.status != "ready" {
            enqueue_repair(&mut tx, &node, &item.object_key, now).await?;
        }
    }
    let objects: Vec<Object> = sqlx::query_as(
        "SELECT o.object_key, o.size_bytes,
             EXISTS(SELECT 1 FROM storage_audio_objects a
                 WHERE a.node_id = o.node_id AND a.object_key = o.object_key) AS audio,
             (EXISTS(SELECT 1 FROM storage_artwork_objects a
                 WHERE a.node_id = o.node_id AND a.object_key = o.object_key) OR EXISTS(SELECT 1 FROM background_artwork_objects a
                 WHERE a.node_id = o.node_id AND a.object_key = o.object_key)) AS artwork,
             o.verified_at
         FROM storage_objects o WHERE o.node_id = ?1 AND o.object_key > ?2
           AND NOT EXISTS (SELECT 1 FROM storage_deletions d
               WHERE d.node_id = o.node_id AND d.object_key = o.object_key AND d.completed_at IS NULL)
         ORDER BY o.object_key LIMIT 8",
    )
    .bind(node)
    .bind(input.after.unwrap_or_default())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"objects": objects}))))
}
