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

use super::{nodes::authenticate_node, StorageState};
use crate::auth::{authenticate, local_peer, now_ms, AuthFailure};
use crate::operations::respond;

const TTL_MS: i64 = 60_000;
// SQLite stores sizes as signed 64-bit integers; this is not a media size policy.
const MAX_AUDIO_BYTES: i64 = i64::MAX;
const MAX_ARTWORK_BYTES: i64 = 8 * 1024 * 1024;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/read-ticket", post(issue))
        .route("/v1/storage/artwork-ticket", post(issue_artwork))
        .route(
            "/v1/storage/artwork-override-ticket",
            post(issue_artwork_override),
        )
        .route("/v1/storage/lyrics-ticket", post(issue_lyrics))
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio_object_key: Option<String>,
}

async fn issue(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<ReadInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    issue_for(&state, &headers, input.recording_id, false).await
}

async fn issue_artwork(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<ArtworkInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    issue_for(&state, &headers, input.release_id, true).await
}

async fn issue_artwork_override(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<crate::catalog::artwork_override::Target>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(target) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    let current = crate::catalog::artwork_override::load(&mut tx, target).await?;
    let selection = current.selection.as_ref();
    let asset = selection.and_then(|s| s.asset_id.as_deref());
    let candidate: Option<Candidate> = if let Some(id) = asset {
        sqlx::query_as(
            "SELECT a.id AS asset_id, n.id AS node_id, n.generation,n.endpoint,
                o.object_key,o.size_bytes,a.mime_type,NULL AS duration_ms
         FROM artwork_assets a JOIN storage_artwork_objects x ON x.asset_id=a.id
         JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
         JOIN storage_nodes n ON n.id=o.node_id
         JOIN storage_asset_permissions p ON p.asset_id=a.id AND p.kind='artwork'
         WHERE a.id=?1 AND a.variant='manual' AND o.size_bytes BETWEEN 1 AND ?2
           AND o.status='ready' AND o.object_key=a.sha256 AND o.size_bytes=a.size_bytes
           AND n.enabled=1 AND n.revoked_at IS NULL AND n.forgotten=0
           AND n.last_heartbeat>?3 AND n.generation=o.generation
         ORDER BY n.id LIMIT 1",
        )
        .bind(id)
        .bind(MAX_ARTWORK_BYTES)
        .bind(now - TTL_MS)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        None
    };
    tx.commit().await?;
    let grant = if let Some(item) = candidate {
        let claims = Claims {
            issuer: state.grant.storage_public_key(),
            scope: "artwork:read".into(),
            asset_id: item.asset_id,
            node_id: item.node_id,
            generation: item.generation,
            object_key: item.object_key,
            size_bytes: item.size_bytes,
            mime_type: item.mime_type,
            user_id: session.user.id,
            device_id: session.device_id,
            session_id: session.session_id,
            expires_at_ms: now + TTL_MS,
            audio_object_key: None,
        };
        let payload = serde_json::to_vec(&claims).map_err(|_| AuthFailure::Unavailable)?;
        Some(
            json!({"ticket":state.grant.sign_storage(&payload),"endpoint":item.endpoint,
            "object_key":claims.object_key,"size_bytes":claims.size_bytes,"mime_type":claims.mime_type,
            "duration_ms":null,"expires_at_ms":claims.expires_at_ms}),
        )
    } else {
        None
    };
    Ok(respond(
        StatusCode::OK,
        Some(json!({
          "revision": current.revision, "locked": current.locked,
          "selected": selection.map(|s| s.choice), "grant": grant
        })),
    ))
}

async fn issue_lyrics(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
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
    let candidate: Option<(String, String, i64, String, String, String, i64)> =
        if super::lyrics::enabled() {
            sqlx::query_as(
                "SELECT c.asset_id,c.node_id,c.generation,c.endpoint,c.audio_digest,l.digest,l.size_bytes
                 FROM storage_lyrics_candidates c JOIN storage_lyrics l
                   ON l.node_id=c.node_id AND l.asset_id=c.asset_id
                 WHERE c.recording_id=?1 AND l.status='ready' AND l.generation=c.generation
                   AND l.query=c.query AND c.last_heartbeat>?2
                 ORDER BY CASE l.format WHEN 'lrc' THEN 0 ELSE 1 END,c.asset_id,c.node_id LIMIT 1",
            )
            .bind(input.recording_id.to_string())
            .bind(now-TTL_MS)
            .fetch_optional(&mut *tx)
            .await?
        } else {
            None
        };
    tx.commit().await?;
    let Some((asset_id, node_id, generation, endpoint, audio_digest, digest, size_bytes)) =
        candidate
    else {
        return Ok(respond(StatusCode::OK, Some(json!({"grant":null}))));
    };
    let claims = Claims {
        issuer: state.grant.storage_public_key(),
        scope: "lyrics:read".into(),
        asset_id,
        node_id,
        generation,
        object_key: digest,
        size_bytes,
        mime_type: "application/json".into(),
        user_id: session.user.id,
        device_id: session.device_id,
        session_id: session.session_id,
        expires_at_ms: now + TTL_MS,
        audio_object_key: Some(audio_digest),
    };
    let payload = serde_json::to_vec(&claims).map_err(|_| AuthFailure::Unavailable)?;
    let ticket = state.grant.sign_storage(&payload);
    Ok(respond(
        StatusCode::OK,
        Some(json!({"grant":{
            "ticket":ticket,"endpoint":endpoint,"object_key":claims.object_key,
            "size_bytes":claims.size_bytes,"mime_type":claims.mime_type,
            "duration_ms":null,"expires_at_ms":claims.expires_at_ms
        }})),
    ))
}

async fn issue_for(
    state: &StorageState,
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
         WHERE a.release_id = ?1 AND a.variant <> 'manual' AND o.size_bytes BETWEEN 1 AND ?2
           AND o.status = 'ready' AND o.object_key = a.sha256 AND o.size_bytes = a.size_bytes
           AND a.mime_type IN ('image/jpeg', 'image/png', 'image/webp')
           AND EXISTS (SELECT 1 FROM storage_asset_permissions p WHERE p.asset_id = a.id AND p.kind = 'artwork')
           AND n.enabled = 1 AND n.revoked_at IS NULL
           AND n.last_heartbeat > ?3 AND o.generation = n.generation
         ORDER BY a.revision DESC, a.id, n.id LIMIT 1"
    } else {
        concat!(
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
                     WHEN 'wav' THEN 'audio/wav' WHEN 'aac' THEN 'audio/aac'
                     WHEN 'ogg' THEN 'audio/ogg' END AS mime_type, a.duration_ms
         FROM audio_assets a JOIN linked l ON l.id = a.recording_id
         JOIN storage_audio_objects x ON x.asset_id = a.id
         JOIN storage_objects o ON o.node_id = x.node_id AND o.object_key = x.object_key
         JOIN storage_nodes n ON n.id = o.node_id
         WHERE ",
            include_str!("ready_audio.sql"),
            "
           AND o.size_bytes <= ?2
           AND n.last_heartbeat > ?3 ",
            include_str!("read_audio_order.sql")
        )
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
    let provenance = match candidate.as_ref().filter(|_| !artwork) {
        Some(candidate) => {
            super::provenance::read_asset(&mut tx, &candidate.asset_id, &session.user.id).await?
        }
        None => super::provenance::ReadProvenance::default(),
    };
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
        audio_object_key: None,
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
            "origin": provenance.origin,
            "measured_audio": provenance.measured_audio,
            "local_file": provenance.local_file,
            "declared_import_origin": provenance.import_label,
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
    State(state): State<Arc<StorageState>>,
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
        || !matches!(
            claims.scope.as_str(),
            "audio:read" | "artwork:read" | "lyrics:read" | "background:read"
        )
        || claims.node_id != node
        || claims.generation != input.generation
        || claims.object_key != input.object_key
        || claims.expires_at_ms <= now
        || claims.expires_at_ms > now + TTL_MS
    {
        return Err(AuthFailure::Forbidden);
    }
    if claims.scope == "lyrics:read" {
        if !super::lyrics::enabled() || claims.mime_type != "application/json" {
            return Err(AuthFailure::Forbidden);
        }
        let allowed: bool = sqlx::query_scalar(
            "SELECT EXISTS(
               SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
               JOIN devices d ON d.id=s.device_id AND d.user_id=s.user_id
               JOIN storage_lyrics_candidates c ON c.node_id=?1 AND c.asset_id=?2
               JOIN storage_lyrics l ON l.node_id=c.node_id AND l.asset_id=c.asset_id
               WHERE s.id=?3 AND s.user_id=?4 AND s.device_id=?5 AND s.revoked_at IS NULL
                 AND s.expires_at>?6 AND d.revoked_at IS NULL AND u.status='active'
                 AND c.generation=?7 AND c.last_heartbeat>?8 AND c.audio_digest=?9
                 AND l.generation=c.generation AND l.query=c.query AND l.status='ready'
                 AND l.digest=?10 AND l.size_bytes=?11
             )",
        )
        .bind(&node)
        .bind(&claims.asset_id)
        .bind(&claims.session_id)
        .bind(&claims.user_id)
        .bind(&claims.device_id)
        .bind(now)
        .bind(input.generation)
        .bind(now - TTL_MS)
        .bind(&claims.audio_object_key)
        .bind(&claims.object_key)
        .bind(claims.size_bytes)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        if !allowed {
            return Err(AuthFailure::Forbidden);
        }
        return Ok(respond(
            StatusCode::OK,
            Some(json!({
                "size_bytes":claims.size_bytes,"mime_type":claims.mime_type
            })),
        ));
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
                       AND ((a.container = 'm4a' AND a.codec IN ('aac','alac') AND ?12 = 'audio/mp4')
                         OR (a.container = 'flac' AND a.codec = 'flac' AND ?12 = 'audio/flac')
                         OR (a.container = 'mp3' AND a.codec = 'mp3' AND ?12 = 'audio/mpeg')
                          OR (a.container = 'aac' AND a.codec = 'aac' AND ?12 = 'audio/aac')
                          OR (a.container = 'ogg' AND a.codec IN ('opus','vorbis') AND ?12 = 'audio/ogg')
                         OR (a.container = 'wav' AND a.codec IN ('pcm_u8','pcm_s16le','pcm_s24le','pcm_s32le','pcm_f32le','pcm_f64le') AND ?12 = 'audio/wav'))
                 ))
                 OR (?11 = 'background:read' AND EXISTS (
                     SELECT 1 FROM background_artwork_objects b
                     WHERE b.source_digest = ?9 AND b.node_id = n.id AND b.object_key = o.object_key
                       AND b.mime_type = ?12 AND (b.variant = 'upscaled' OR (b.variant = 'original' AND u.role = 'admin' AND d.platform = 'windows' AND s.desktop_authorized=1))
                 ))
                 OR (?11 = 'artwork:read' AND EXISTS (
                     SELECT 1 FROM storage_artwork_objects x JOIN artwork_assets a ON a.id = x.asset_id
                     JOIN storage_asset_permissions p ON p.asset_id = a.id AND p.kind = 'artwork'
                     WHERE x.node_id = n.id AND x.object_key = o.object_key AND a.id = ?9
                       AND a.sha256 = o.object_key AND a.size_bytes = o.size_bytes
                       AND a.mime_type = ?12 AND ?12 IN ('image/jpeg', 'image/png', 'image/webp')
                       AND (a.variant <> 'manual' OR EXISTS (
                           SELECT 1 FROM catalog_artwork_overrides active
                           WHERE active.asset_id = a.id AND active.source = 'upload'
                       ))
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
