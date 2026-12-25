//! Live playback position report. The client sends the now-playing recording
//! followed by the next queued tracks; `queue::claim` prefers them without
//! touching the stored acquisition priorities.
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
use uuid::Uuid;

use super::{
    queue::{PRIORITY_CURRENT_TRACK, PRIORITY_PRELOAD},
    StorageState,
};
use crate::{
    auth::{authenticate, local_peer, now_ms, AuthFailure},
    operations::respond,
};

/// Now playing plus the preload window the client keeps warm.
const MAX_TRACKS: usize = 8;
const PRESENCE_TTL_MS: i64 = 60_000;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new().route("/v1/storage/playback-presence", post(report))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportInput {
    /// Ordered: position 0 is now playing, the rest are the next queue tracks.
    tracks: Vec<Uuid>,
}

async fn report(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<ReportInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.tracks.len() > MAX_TRACKS {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin().await?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    sqlx::query("DELETE FROM storage_playback_presence WHERE device_id = ?1")
        .bind(&session.device_id)
        .execute(&mut *tx)
        .await?;
    for (position, recording) in input.tracks.iter().enumerate() {
        sqlx::query(
            "INSERT INTO storage_playback_presence (device_id, position, recording_id, last_seen)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(&session.device_id)
        .bind(position as i64)
        .bind(recording.to_string())
        .bind(now)
        .execute(&mut *tx)
        .await?;
        // Raise queued work for the live window; claim re-orders by presence,
        // so a stale high priority never delays the current track.
        let bump = if position == 0 {
            PRIORITY_CURRENT_TRACK
        } else {
            PRIORITY_PRELOAD
        };
        sqlx::query(
            "UPDATE storage_jobs SET priority = MAX(priority, ?2)
             WHERE recording_id = ?1 AND status IN ('queued', 'retry')",
        )
        .bind(recording.to_string())
        .bind(bump)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("DELETE FROM storage_playback_presence WHERE last_seen <= ?1")
        .bind(now - PRESENCE_TTL_MS)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"ok": true}))))
}
