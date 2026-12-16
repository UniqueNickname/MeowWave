//! Node-owned, metadata-only lyric reconciliation. No lyric body reaches Server.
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

use super::{nodes::authenticate_node, StorageState};
use crate::auth::{local_peer, now_ms, AuthFailure};
use crate::operations::respond;

mod upload;

const MONTH_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const MAX_SIZE: i64 = 2 * 1024 * 1024;

const PROVIDER_NEXT: &str = "WITH RECURSIVE available(device_id,recording_id) AS (
                 SELECT d.device_id,d.recording_id FROM device_availability d
                 JOIN devices dev ON dev.id=d.device_id AND dev.revoked_at IS NULL
                 JOIN users u ON u.id=d.user_id AND u.status='active'
                 WHERE d.state='available'
                 UNION SELECT a.device_id,r.merged_to FROM available a
                 JOIN recordings r ON r.id=a.recording_id WHERE r.merged_to IS NOT NULL
             )
             SELECT c.asset_id,c.recording_id,c.audio_digest,c.query
             FROM storage_lyrics_candidates c LEFT JOIN storage_lyrics l
                 ON l.node_id=c.node_id AND l.asset_id=c.asset_id
             WHERE c.node_id=?1 AND c.generation=?2 AND length(c.query)<=4096
               AND (l.asset_id IS NULL OR l.generation<>c.generation
                    OR l.query<>c.query OR l.next_attempt_at<=?3)
               AND ((l.status='ready' AND l.generation=c.generation AND l.query=c.query)
                 OR NOT EXISTS (
                 SELECT 1 FROM available a
                 WHERE a.recording_id=c.recording_id
                 AND (EXISTS (SELECT 1 FROM storage_lyrics_upload_presence p
                        WHERE p.device_id=a.device_id AND p.last_seen>?3-60000)
                      OR EXISTS (SELECT 1 FROM storage_objects o
                        WHERE o.node_id=c.node_id AND o.object_key=c.audio_digest
                        AND o.verified_at>?3-30000))
                 AND NOT EXISTS (SELECT 1 FROM storage_lyrics_upload_skips skip
                     WHERE skip.device_id=a.device_id AND skip.node_id=c.node_id
                       AND skip.asset_id=c.asset_id AND skip.until_ms>?3)
               ))
             ORDER BY coalesce(l.next_attempt_at,0),c.asset_id LIMIT 1";

pub(crate) fn enabled() -> bool {
    std::env::var("MEOWWAVE_SHARED_LYRICS_ENABLED")
        .is_ok_and(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true"))
}

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/lyrics/next", post(next))
        .route("/v1/storage/lyrics/complete", post(complete))
        .merge(upload::router())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NextInput {
    generation: i64,
}

async fn next(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<NextInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let target: Option<(String, String, String, String)> = if enabled() {
        sqlx::query_as(PROVIDER_NEXT)
            .bind(&node)
            .bind(input.generation)
            .bind(now)
            .fetch_optional(&mut *tx)
            .await?
    } else {
        None
    };
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(
            json!({"target":target.map(|(asset_id,recording_id,audio_digest,query)| json!({
                "asset_id":asset_id,"recording_id":recording_id,"audio_digest":audio_digest,"query":query
            }))}),
        ),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompleteInput {
    generation: i64,
    asset_id: Uuid,
    audio_digest: String,
    query: String,
    status: String,
    digest: Option<String>,
    size_bytes: Option<i64>,
    format: Option<String>,
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl CompleteInput {
    fn valid(&self) -> bool {
        if !valid_digest(&self.audio_digest) || self.query.len() > 4096 || self.generation <= 0 {
            return false;
        }
        match self.status.as_str() {
            "ready" => {
                self.digest.as_deref().is_some_and(valid_digest)
                    && self
                        .size_bytes
                        .is_some_and(|size| (1..=MAX_SIZE).contains(&size))
                    && matches!(self.format.as_deref(), Some("lrc" | "plain"))
            }
            "missing" | "retry" => {
                self.digest.is_none() && self.size_bytes.is_none() && self.format.is_none()
            }
            _ => false,
        }
    }
}

async fn complete(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<CompleteInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !input.valid() {
        return Err(AuthFailure::Validation);
    }
    if !enabled() {
        return Err(AuthFailure::Forbidden);
    }
    let mut tx = state.database.begin().await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let asset = input.asset_id.to_string();
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM storage_lyrics_candidates
            WHERE node_id=? AND generation=? AND asset_id=? AND audio_digest=? AND query=?)",
    )
    .bind(&node)
    .bind(input.generation)
    .bind(&asset)
    .bind(&input.audio_digest)
    .bind(&input.query)
    .fetch_one(&mut *tx)
    .await?;
    if !valid {
        return Err(AuthFailure::Forbidden);
    }
    let failures = if input.status == "retry" {
        let previous: Option<i64> = sqlx::query_scalar(
            "SELECT failures FROM storage_lyrics WHERE node_id=? AND asset_id=? AND query=? AND generation=?",
        )
        .bind(&node)
        .bind(&asset)
        .bind(&input.query)
        .bind(input.generation)
        .fetch_optional(&mut *tx)
        .await?;
        previous.unwrap_or(0).saturating_add(1).min(16)
    } else {
        0
    };
    let delay = if input.status == "retry" {
        (60_000_i64 << (failures - 1).min(6)).min(3_600_000)
    } else {
        MONTH_MS
    };
    sqlx::query(
        "INSERT INTO storage_lyrics(node_id,asset_id,generation,query,status,digest,size_bytes,format,next_attempt_at,failures)
         VALUES (?,?,?,?,?,?,?,?,?,?) ON CONFLICT(node_id,asset_id) DO UPDATE SET
         generation=excluded.generation,query=excluded.query,status=excluded.status,
         digest=excluded.digest,size_bytes=excluded.size_bytes,format=excluded.format,
         next_attempt_at=excluded.next_attempt_at,failures=excluded.failures",
    )
    .bind(&node)
    .bind(asset)
    .bind(input.generation)
    .bind(input.query)
    .bind(input.status)
    .bind(input.digest)
    .bind(input.size_bytes)
    .bind(input.format)
    .bind(now.saturating_add(delay))
    .bind(failures)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"accepted":true}))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_never_accepts_text_or_unbounded_objects() {
        let mut input = CompleteInput {
            generation: 1,
            asset_id: Uuid::new_v4(),
            audio_digest: "a".repeat(64),
            query: "{}".into(),
            status: "ready".into(),
            digest: Some("b".repeat(64)),
            size_bytes: Some(100),
            format: Some("lrc".into()),
        };
        assert!(input.valid());
        input.size_bytes = Some(MAX_SIZE + 1);
        assert!(!input.valid());
        input.status = "missing".into();
        assert!(!input.valid());
        input.size_bytes = None;
        input.digest = None;
        input.format = None;
        assert!(input.valid());
    }
}
