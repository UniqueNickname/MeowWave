//! Server only exchanges bounded upload metadata. Raster bytes go directly
//! from the Windows client to its chosen, authenticated Storage node.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Json, Router,
};
use meowwave_native_music::artwork_upload::{valid_bytes, UploadGrant, GRANT_TTL_MS, SCOPE};
use serde::Deserialize;
use serde_json::json;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use super::{nodes::authenticate_node, StorageState};
use crate::{
    auth::{authenticate, idempotency_key, local_peer, now_ms, AuthFailure},
    catalog::artwork_override::{self, Choice, Kind, Selection, Target},
    operations::{audit, respond},
};

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/admin/artwork/upload-ticket", post(issue))
        .route("/v1/storage/artwork-override/authorize", post(authorize))
        .route("/v1/storage/artwork-override/complete", post(complete))
        .layer(DefaultBodyLimit::max(8192))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    target: Target,
    revision: i64,
    digest: String,
    size_bytes: u64,
}

#[derive(sqlx::FromRow)]
struct Node {
    id: String,
    generation: i64,
    endpoint: String,
    disk_budget_bytes: i64,
}

async fn issue(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Upload>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let request = idempotency_key(&headers).ok_or(AuthFailure::Validation)?;
    if input.revision < 0 || !valid_bytes(&input.digest, input.size_bytes) {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin().await?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if !session.is_desktop_admin() {
        return Err(AuthFailure::Forbidden);
    }
    artwork_override::check_target(&mut tx, input.target).await?;
    if artwork_override::load(&mut tx, input.target)
        .await?
        .revision
        != input.revision
    {
        return Err(AuthFailure::SyncConflict);
    }
    let node: Node = sqlx::query_as(
        "SELECT n.id,n.generation,n.endpoint,p.disk_budget_bytes
         FROM storage_nodes n CROSS JOIN storage_policy p
         WHERE n.enabled=1 AND n.revoked_at IS NULL AND n.forgotten=0 AND n.role='builtin'
           AND n.last_heartbeat>? AND n.disk_free_bytes>=? AND p.disk_budget_bytes>=?
           AND NOT EXISTS(SELECT 1 FROM storage_deletions d WHERE d.node_id=n.id AND d.completed_at IS NULL)
         ORDER BY n.last_heartbeat DESC,n.id LIMIT 1",
    )
    .bind(now - GRANT_TTL_MS)
    .bind(input.size_bytes as i64)
    .bind(input.size_bytes as i64)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AuthFailure::Unavailable)?;
    tx.commit().await?;
    let grant = UploadGrant {
        scope: SCOPE.into(),
        node_id: node.id,
        generation: node.generation,
        entity_kind: input.target.kind.as_str().into(),
        entity_id: input.target.id.to_string(),
        revision: input.revision,
        request_id: request.to_string(),
        session_id: session.session_id,
        user_id: session.user.id,
        device_id: session.device_id,
        expires_at_ms: now + GRANT_TTL_MS,
        digest: input.digest,
        size_bytes: input.size_bytes,
        disk_budget_bytes: u64::try_from(node.disk_budget_bytes)
            .map_err(|_| AuthFailure::Unavailable)?,
    };
    let payload = serde_json::to_vec(&grant).map_err(|_| AuthFailure::Unavailable)?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "endpoint": node.endpoint,
            "ticket": state.grant.sign_storage(&payload),
        })),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Redeem {
    generation: i64,
    ticket: String,
}

async fn grant(
    tx: &mut Transaction<'_, Sqlite>,
    state: &StorageState,
    headers: &HeaderMap,
    input: &Redeem,
    now: i64,
) -> Result<(UploadGrant, Target), AuthFailure> {
    if input.ticket.len() > 4096 {
        return Err(AuthFailure::Validation);
    }
    let node = authenticate_node(tx, headers, input.generation).await?;
    let payload = state
        .grant
        .verify_storage(&input.ticket)
        .ok_or(AuthFailure::Forbidden)?;
    let grant: UploadGrant =
        serde_json::from_slice(&payload).map_err(|_| AuthFailure::Forbidden)?;
    if grant.scope != SCOPE
        || grant.node_id != node
        || grant.generation != input.generation
        || grant.expires_at_ms <= now
        || grant.expires_at_ms > now + GRANT_TTL_MS
        || grant.revision < 0
        || !valid_bytes(&grant.digest, grant.size_bytes)
    {
        return Err(AuthFailure::Forbidden);
    }
    let authorized: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
         JOIN devices d ON d.id=s.device_id AND d.user_id=s.user_id
         WHERE s.id=? AND s.user_id=? AND s.device_id=? AND s.revoked_at IS NULL
           AND s.expires_at>? AND s.access_expires_at>? AND d.revoked_at IS NULL
           AND u.status='active' AND u.role='admin' AND s.desktop_authorized=1)
         AND NOT EXISTS(SELECT 1 FROM storage_deletions WHERE node_id=? AND completed_at IS NULL)",
    )
    .bind(&grant.session_id)
    .bind(&grant.user_id)
    .bind(&grant.device_id)
    .bind(now)
    .bind(now)
    .bind(&node)
    .fetch_one(&mut **tx)
    .await?;
    if !authorized {
        return Err(AuthFailure::Forbidden);
    }
    let kind = match grant.entity_kind.as_str() {
        "artist" => Kind::Artist,
        "release" => Kind::Release,
        "recording" => Kind::Recording,
        _ => return Err(AuthFailure::Forbidden),
    };
    let id = Uuid::parse_str(&grant.entity_id).map_err(|_| AuthFailure::Forbidden)?;
    artwork_override::check_target(tx, Target { kind, id }).await?;
    Ok((grant, Target { kind, id }))
}

async fn authorize(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Redeem>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin().await?;
    let (grant, target) = grant(&mut tx, &state, &headers, &input, now).await?;
    if artwork_override::load(&mut tx, target).await?.revision != grant.revision {
        return Err(AuthFailure::SyncConflict);
    }
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"authorized":true}))))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Completion {
    claim: Redeem,
    mime_type: String,
    width: i64,
    height: i64,
}

async fn complete(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Completion>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !matches!(
        input.mime_type.as_str(),
        "image/jpeg" | "image/png" | "image/webp"
    ) || !(1..=4096).contains(&input.width)
        || !(1..=4096).contains(&input.height)
    {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (grant, target) = grant(&mut tx, &state, &headers, &input.claim, now).await?;
    let current = artwork_override::load(&mut tx, target).await?;
    let same_revision = current.revision == grant.revision;
    let asset_id = Uuid::new_v5(
        &target.id,
        format!(
            "meowwave:artwork:{}:{}:{}",
            target.kind.as_str(),
            grant.digest,
            grant.request_id
        )
        .as_bytes(),
    )
    .to_string();
    if !same_revision {
        if current.revision == grant.revision.saturating_add(1)
            && current.selection.as_ref().and_then(|s| s.asset_id.as_ref()) == Some(&asset_id)
        {
            return Ok(respond(
                StatusCode::OK,
                Some(json!({"revision":current.revision})),
            ));
        }
        return Err(AuthFailure::SyncConflict);
    }
    let changed = sqlx::query(
        "INSERT INTO storage_objects (node_id,object_key,size_bytes,generation,status,verified_at)
         VALUES (?,?,?,?,'ready',?)
         ON CONFLICT(node_id,object_key) DO UPDATE SET
           generation=excluded.generation,status='ready',verified_at=excluded.verified_at
         WHERE storage_objects.size_bytes=excluded.size_bytes",
    )
    .bind(&grant.node_id)
    .bind(&grant.digest)
    .bind(grant.size_bytes as i64)
    .bind(grant.generation)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    let entity = target.id.to_string();
    sqlx::query(
        "INSERT INTO artwork_assets
           (id,artist_id,release_id,recording_id,provenance,sha256,size_bytes,mime_type,width,height,variant,revision)
         VALUES (?,?,?,?,'administrator upload',?,?,?,?,?,'manual',?)",
    )
    .bind(&asset_id).bind((target.kind==Kind::Artist).then_some(&entity))
    .bind((target.kind==Kind::Release).then_some(&entity))
    .bind((target.kind==Kind::Recording).then_some(&entity))
    .bind(&grant.digest).bind(grant.size_bytes as i64).bind(&input.mime_type)
    .bind(input.width).bind(input.height).bind(current.revision.saturating_add(1))
    .execute(&mut *tx).await?;
    sqlx::query("INSERT INTO storage_artwork_objects VALUES (?,?,?)")
        .bind(&asset_id)
        .bind(&grant.node_id)
        .bind(&grant.digest)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO storage_asset_permissions VALUES (?,'artwork','administrator upload',?)",
    )
    .bind(&asset_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let selection = Selection {
        choice: Choice::Upload,
        external_id: None,
        remote_url: None,
        asset_id: Some(asset_id),
    };
    let revision = artwork_override::replace(
        &mut tx,
        target,
        grant.revision,
        current.locked,
        Some(&selection),
    )
    .await?;
    audit(
        &mut tx,
        &grant.user_id,
        "upload_catalog_artwork",
        "catalog_artwork",
        &format!("{}:{entity}", target.kind.as_str()),
        &grant.request_id,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"revision":revision}))))
}
