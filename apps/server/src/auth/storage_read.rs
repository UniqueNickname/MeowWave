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

pub(super) fn router() -> Router<Arc<AuthState>> {
    Router::new()
        .route("/v1/storage/read-ticket", post(issue))
        .route("/v1/storage/read/authorize", post(authorize))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadInput {
    recording_id: Uuid,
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
    let mut tx = state.database.begin().await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    let candidate: Option<Candidate> = sqlx::query_as(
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
                     WHEN 'wav' THEN 'audio/wav' END AS mime_type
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
         ORDER BY a.bitrate DESC, a.id, n.id LIMIT 1",
    )
    .bind(input.recording_id.to_string())
    .bind(MAX_AUDIO_BYTES)
    .bind(now - TTL_MS)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let Some(candidate) = candidate else {
        return Ok(respond(StatusCode::OK, Some(json!({"grant": null}))));
    };
    let claims = Claims {
        issuer: state.grant.storage_public_key(),
        scope: "audio:read".to_owned(),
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
        || claims.scope != "audio:read"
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
             JOIN storage_audio_objects x ON x.node_id = n.id AND x.object_key = o.object_key
             JOIN audio_assets a ON a.id = x.asset_id
             WHERE s.id = ?3 AND s.user_id = ?4 AND s.device_id = ?5
               AND s.revoked_at IS NULL AND s.expires_at > ?6
               AND d.revoked_at IS NULL AND u.status = 'active'
               AND n.enabled = 1 AND n.revoked_at IS NULL AND n.generation = ?7
               AND n.last_heartbeat > ?8 AND o.generation = n.generation
               AND o.status = 'ready' AND a.id = ?9
               AND a.verification_state = 'verified'
               AND EXISTS (SELECT 1 FROM storage_asset_permissions p WHERE p.asset_id = a.id AND p.kind = 'audio')
               AND a.sha256 = o.object_key AND a.size_bytes = o.size_bytes
               AND o.size_bytes = ?10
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
