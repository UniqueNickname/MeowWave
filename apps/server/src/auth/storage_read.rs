//! Short-lived, signed read capabilities. Server issues and validates metadata
//! only; it never receives audio bytes.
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

use super::{
    admin::respond,
    login::{local_peer, AuthFailure, AuthState},
    now_ms,
    session::authenticate,
    storage_nodes::authenticate_node,
};

const TTL_MS: i64 = 60_000;
const MAX_AUDIO_BYTES: i64 = 40 * 1024 * 1024;
const MAX_ARTWORK_BYTES: i64 = 8 * 1024 * 1024;

pub(super) fn router() -> Router<Arc<AuthState>> {
    Router::new()
        .route("/v1/storage/read-ticket", post(issue))
        .route("/v1/storage/artwork-ticket", post(issue_artwork))
        .route("/v1/storage/read/authorize", post(authorize))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadInput {
    recording_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtworkInput {
    release_id: Uuid,
}

#[derive(sqlx::FromRow)]
struct Candidate {
    asset_id: String,
    node_id: String,
    generation: i64,
    endpoint: String,
    object_key: String,
    size_bytes: i64,
    mime_type: String,
    duration_ms: Option<i64>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Claims {
    issuer: String,
    scope: String,
    asset_id: String,
    node_id: String,
    generation: i64,
    object_key: String,
    size_bytes: i64,
    mime_type: String,
    user_id: String,
    device_id: String,
    session_id: String,
    expires_at_ms: i64,
}

async fn issue(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<ReadInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    issue_for(&state, &headers, input.recording_id, false).await
}

async fn issue_artwork(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<ArtworkInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    issue_for(&state, &headers, input.release_id, true).await
}

async fn issue_for(
    state: &AuthState,
    headers: &HeaderMap,
    id: Uuid,
    artwork: bool,
) -> Result<Response, AuthFailure> {
    let mut tx = state.database.begin().await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut *tx, headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    let query = if artwork {
        "SELECT a.id AS asset_id, n.id AS node_id, n.generation, n.endpoint,
                o.object_key, o.size_bytes, a.mime_type, NULL AS duration_ms
         FROM artwork_assets a JOIN storage_artwork_objects x ON x.asset_id = a.id
         JOIN storage_objects o ON o.node_id = x.node_id AND o.object_key = x.object_key
         JOIN storage_nodes n ON n.id = o.node_id
         WHERE a.release_id = ?1 AND o.size_bytes BETWEEN 1 AND ?2
           AND o.status = 'ready' AND o.object_key = a.sha256 AND o.size_bytes = a.size_bytes
           AND a.mime_type IN ('image/jpeg', 'image/png', 'image/webp')
           AND EXISTS (SELECT 1 FROM storage_asset_permissions p WHERE p.asset_id = a.id AND p.kind = 'artwork')
           AND n.enabled = 1 AND n.revoked_at IS NULL
           AND n.last_heartbeat > ?3 AND o.generation = n.generation
         ORDER BY a.revision DESC, a.id, n.id LIMIT 1"
    } else {
        "WITH RECURSIVE ancestors(id, merged_to) AS (
             SELECT id, merged_to FROM recordings WHERE id = ?1
             UNION SELECT r.id, r.merged_to FROM recordings r
             JOIN ancestors a ON r.id = a.merged_to
         ), linked(id) AS (
             SELECT id FROM ancestors WHERE merged_to IS NULL
             UNION SELECT r.id FROM recordings r JOIN linked l ON r.merged_to = l.id
         )
         SELECT a.id AS asset_id, n.id AS node_id, n.generation, n.endpoint,
                o.object_key, o.size_bytes,
                CASE a.container WHEN 'm4a' THEN 'audio/mp4'
                     WHEN 'flac' THEN 'audio/flac' WHEN 'mp3' THEN 'audio/mpeg'
                     WHEN 'wav' THEN 'audio/wav' END AS mime_type, a.duration_ms
         FROM audio_assets a JOIN linked l ON l.id = a.recording_id
         JOIN storage_audio_objects x ON x.asset_id = a.id
         JOIN storage_objects o ON o.node_id = x.node_id AND o.object_key = x.object_key
         JOIN storage_nodes n ON n.id = o.node_id
         WHERE a.verification_state = 'verified' AND o.status = 'ready'
           AND EXISTS (SELECT 1 FROM storage_asset_permissions p WHERE p.asset_id = a.id AND p.kind = 'audio')
           AND o.object_key = a.sha256 AND o.size_bytes = a.size_bytes
           AND o.size_bytes BETWEEN 1 AND ?2
           AND ((a.container = 'm4a' AND a.codec = 'aac')
             OR (a.container = 'flac' AND a.codec = 'flac')
             OR (a.container = 'mp3' AND a.codec = 'mp3')
             OR (a.container = 'wav' AND a.codec = 'pcm_s16le'))
           AND n.enabled = 1 AND n.revoked_at IS NULL
           AND n.last_heartbeat > ?3 AND o.generation = n.generation
         ORDER BY a.bitrate DESC, a.id, n.id LIMIT 1"
    };
    let candidate: Option<Candidate> = sqlx::query_as(query)
        .bind(id.to_string())
        .bind(if artwork {
            MAX_ARTWORK_BYTES
        } else {
            MAX_AUDIO_BYTES
        })
        .bind(now - TTL_MS)
        .fetch_optional(&mut *tx)
        .await?;
    tx.commit().await?;
    let Some(candidate) = candidate else {
        return Ok(respond(StatusCode::OK, Some(json!({"grant": null}))));
    };
    let claims = Claims {
        issuer: state.grant.storage_public_key(),
        scope: if artwork {
            "artwork:read"
        } else {
            "audio:read"
        }
        .to_owned(),
        asset_id: candidate.asset_id,
        node_id: candidate.node_id,
        generation: candidate.generation,
        object_key: candidate.object_key,
        size_bytes: candidate.size_bytes,
        mime_type: candidate.mime_type,
        user_id: session.user.id,
        device_id: session.device_id,
        session_id: session.session_id,
        expires_at_ms: now + TTL_MS,
    };
    let payload = serde_json::to_vec(&claims).map_err(|_| AuthFailure::Unavailable)?;
    let ticket = state.grant.sign_storage(&payload);
    Ok(respond(
        StatusCode::OK,
        Some(json!({"grant": {
            "ticket": ticket,
            "endpoint": candidate.endpoint,
            "object_key": claims.object_key,
            "size_bytes": claims.size_bytes,
            "mime_type": claims.mime_type,
            "duration_ms": candidate.duration_ms,
            "expires_at_ms": claims.expires_at_ms
        }})),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthorizeInput {
    generation: i64,
    object_key: String,
    ticket: String,
}

async fn authorize(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<AuthorizeInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let payload = state
        .grant
        .verify_storage(&input.ticket)
        .ok_or(AuthFailure::Forbidden)?;
    let claims: Claims = serde_json::from_slice(&payload).map_err(|_| AuthFailure::Forbidden)?;
    if claims.issuer != state.grant.storage_public_key()
        || !matches!(claims.scope.as_str(), "audio:read" | "artwork:read")
        || claims.node_id != node
        || claims.generation != input.generation
        || claims.object_key != input.object_key
        || claims.expires_at_ms <= now
        || claims.expires_at_ms > now + TTL_MS
    {
        return Err(AuthFailure::Forbidden);
    }
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(
             SELECT 1 FROM sessions s
             JOIN users u ON u.id = s.user_id
             JOIN devices d ON d.id = s.device_id AND d.user_id = s.user_id
             JOIN storage_nodes n ON n.id = ?1
             JOIN storage_objects o ON o.node_id = n.id AND o.object_key = ?2
             WHERE s.id = ?3 AND s.user_id = ?4 AND s.device_id = ?5
               AND s.revoked_at IS NULL AND s.expires_at > ?6
               AND d.revoked_at IS NULL AND u.status = 'active'
               AND n.enabled = 1 AND n.revoked_at IS NULL AND n.generation = ?7
               AND n.last_heartbeat > ?8 AND o.generation = n.generation
               AND o.status = 'ready' AND o.size_bytes = ?10
               AND (
                 (?11 = 'audio:read' AND EXISTS (
                     SELECT 1 FROM storage_audio_objects x JOIN audio_assets a ON a.id = x.asset_id
                     JOIN storage_asset_permissions p ON p.asset_id = a.id AND p.kind = 'audio'
                     WHERE x.node_id = n.id AND x.object_key = o.object_key AND a.id = ?9
                       AND a.verification_state = 'verified'
                       AND a.sha256 = o.object_key AND a.size_bytes = o.size_bytes
                       AND ((a.container = 'm4a' AND a.codec = 'aac' AND ?12 = 'audio/mp4')
                         OR (a.container = 'flac' AND a.codec = 'flac' AND ?12 = 'audio/flac')
                         OR (a.container = 'mp3' AND a.codec = 'mp3' AND ?12 = 'audio/mpeg')
                         OR (a.container = 'wav' AND a.codec = 'pcm_s16le' AND ?12 = 'audio/wav'))
                 ))
                 OR (?11 = 'artwork:read' AND EXISTS (
                     SELECT 1 FROM storage_artwork_objects x JOIN artwork_assets a ON a.id = x.asset_id
                     JOIN storage_asset_permissions p ON p.asset_id = a.id AND p.kind = 'artwork'
                     WHERE x.node_id = n.id AND x.object_key = o.object_key AND a.id = ?9
                       AND a.sha256 = o.object_key AND a.size_bytes = o.size_bytes
                       AND a.mime_type = ?12 AND ?12 IN ('image/jpeg', 'image/png', 'image/webp')
                 ))
               )
         )",
    )
    .bind(node)
    .bind(&claims.object_key)
    .bind(claims.session_id)
    .bind(claims.user_id)
    .bind(claims.device_id)
    .bind(now)
    .bind(input.generation)
    .bind(now - TTL_MS)
    .bind(claims.asset_id)
    .bind(claims.size_bytes)
    .bind(&claims.scope)
    .bind(&claims.mime_type)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    if !allowed {
        return Err(AuthFailure::Forbidden);
    }
    Ok(respond(
        StatusCode::OK,
        Some(json!({"size_bytes": claims.size_bytes, "mime_type": claims.mime_type})),
    ))
}
