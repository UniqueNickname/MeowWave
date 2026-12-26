//! Demand-driven background artwork. The server coordinates leases and
//! signed direct transfers; original/derived bytes stay on Storage.
use super::{nodes::authenticate_node, StorageState};
use crate::{
    auth::{authenticate, local_peer, now_ms, AuthFailure, Session},
    operations::respond,
};
use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use meowwave_native_music::artwork_upload::{
    valid_bytes, UploadGrant, BACKGROUND_MAX_SIDE, BACKGROUND_READ_SCOPE, BACKGROUND_RESULT_SCOPE,
    BACKGROUND_SOURCE_SCOPE, GRANT_TTL_MS,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use std::{net::SocketAddr, sync::Arc};
use uuid::Uuid;

mod queue;

const LEASE_MS: i64 = 120_000;
const MAX_PENDING_PER_USER: i64 = 256;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/background-artwork/request", post(request))
        .route("/v1/storage/background-artwork/queue", get(queue::list))
        .route("/v1/storage/background-artwork/claim", post(claim))
        .route(
            "/v1/storage/background-artwork/result-ticket",
            post(result_ticket),
        )
        .route("/v1/storage/background-artwork/authorize", post(authorize))
        .route("/v1/storage/background-artwork/complete", post(complete))
        .layer(DefaultBodyLimit::max(8192))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Demand {
    source_digest: String,
    size_bytes: u64,
    #[serde(default)]
    lookup_only: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultInput {
    source_digest: String,
    digest: String,
    size_bytes: u64,
    lease_until: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Redemption {
    generation: i64,
    ticket: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Completion {
    claim: Redemption,
    mime_type: String,
    width: i64,
    height: i64,
}
#[derive(sqlx::FromRow)]
struct Node {
    id: String,
    generation: i64,
    endpoint: String,
    disk_budget_bytes: i64,
}
#[derive(sqlx::FromRow)]
struct Image {
    node_id: String,
    generation: i64,
    endpoint: String,
    object_key: String,
    size_bytes: i64,
    mime_type: String,
}

async fn image(
    tx: &mut Transaction<'_, Sqlite>,
    key: &str,
    variant: &str,
    now: i64,
) -> Result<Option<Image>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT b.node_id,n.generation,n.endpoint,b.object_key,o.size_bytes,b.mime_type
        FROM background_artwork_objects b JOIN storage_objects o ON o.node_id=b.node_id AND o.object_key=b.object_key
        JOIN storage_nodes n ON n.id=b.node_id
        WHERE b.source_digest=? AND b.variant=? AND o.status='ready' AND o.generation=n.generation
          AND n.enabled=1 AND n.revoked_at IS NULL AND n.forgotten=0 AND n.last_heartbeat>?
          AND NOT EXISTS(SELECT 1 FROM storage_deletions d WHERE d.node_id=b.node_id AND d.object_key=b.object_key AND d.completed_at IS NULL)
        ORDER BY n.id LIMIT 1")
        .bind(key).bind(variant).bind(now-GRANT_TTL_MS).fetch_optional(&mut **tx).await?)
}

fn read_ticket(
    state: &StorageState,
    session: &Session,
    key: &str,
    media: Image,
    now: i64,
) -> Result<Value, AuthFailure> {
    let payload = serde_json::to_vec(&json!({
        "issuer":state.grant.storage_public_key(),"scope":BACKGROUND_READ_SCOPE,
        "asset_id":key,"node_id":media.node_id,"generation":media.generation,
        "object_key":media.object_key,"size_bytes":media.size_bytes,"mime_type":media.mime_type,
        "user_id":session.user.id,"device_id":session.device_id,"session_id":session.session_id,
        "expires_at_ms":now+GRANT_TTL_MS
    }))
    .map_err(|_| AuthFailure::Unavailable)?;
    Ok(
        json!({"ticket":state.grant.sign_storage(&payload),"endpoint":media.endpoint,
        "object_key":media.object_key,"size_bytes":media.size_bytes,"mime_type":media.mime_type,"expires_at_ms":now+GRANT_TTL_MS}),
    )
}

async fn worker(tx: &mut Transaction<'_, Sqlite>, session: &Session) -> Result<(), AuthFailure> {
    let windows: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devices WHERE id=? AND platform='windows' AND revoked_at IS NULL)")
        .bind(&session.device_id).fetch_one(&mut **tx).await?;
    if !session.is_desktop_admin() || !windows {
        return Err(AuthFailure::Forbidden);
    }
    Ok(())
}

struct UploadSpec<'a> {
    key: &'a str,
    digest: &'a str,
    size: u64,
    scope: &'a str,
    lease_until: i64,
}
async fn upload_ticket(
    tx: &mut Transaction<'_, Sqlite>,
    state: &StorageState,
    session: &Session,
    spec: UploadSpec<'_>,
    now: i64,
) -> Result<Option<Value>, AuthFailure> {
    let UploadSpec {
        key,
        digest,
        size,
        scope,
        lease_until,
    } = spec;
    let node: Option<Node> = sqlx::query_as(
        "SELECT n.id,n.generation,n.endpoint,p.disk_budget_bytes
        FROM storage_nodes n CROSS JOIN storage_policy p WHERE n.enabled=1 AND n.revoked_at IS NULL AND n.role='builtin'
        AND n.forgotten=0 AND n.last_heartbeat>? AND n.disk_free_bytes>=? AND p.disk_budget_bytes>=?
        AND NOT EXISTS(SELECT 1 FROM storage_deletions d WHERE d.node_id=n.id AND d.completed_at IS NULL)
        ORDER BY n.last_heartbeat DESC,n.id LIMIT 1")
        .bind(now-GRANT_TTL_MS).bind(size as i64).bind(size as i64).fetch_optional(&mut **tx).await?;
    let Some(node) = node else {
        return Ok(None);
    };
    let grant = UploadGrant {
        scope: scope.into(),
        node_id: node.id,
        generation: node.generation,
        entity_kind: "background".into(),
        entity_id: key.into(),
        revision: lease_until,
        request_id: Uuid::new_v4().to_string(),
        session_id: session.session_id.clone(),
        user_id: session.user.id.clone(),
        device_id: session.device_id.clone(),
        expires_at_ms: now + GRANT_TTL_MS,
        digest: digest.into(),
        size_bytes: size,
        disk_budget_bytes: u64::try_from(node.disk_budget_bytes)
            .map_err(|_| AuthFailure::Unavailable)?,
    };
    let payload = serde_json::to_vec(&grant).map_err(|_| AuthFailure::Unavailable)?;
    Ok(Some(
        json!({"endpoint":node.endpoint,"ticket":state.grant.sign_storage(&payload)}),
    ))
}

fn ok(body: Value) -> Response {
    respond(StatusCode::OK, Some(body))
}

async fn request(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Demand>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !valid_bytes(&input.source_digest, input.size_bytes) {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    if let Some(media) = image(&mut tx, &input.source_digest, "upscaled", now).await? {
        let ticket = read_ticket(&state, &session, &input.source_digest, media, now)?;
        tx.commit().await?;
        return Ok(ok(json!({"grant":ticket,"upload":null,"state":"ready"})));
    }
    // Android never creates generation or upload work, even if an old or
    // modified client omits lookup_only. Existing ready objects are readable.
    let android: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devices WHERE id=? AND platform='android')",
    )
    .bind(&session.device_id)
    .fetch_one(&mut *tx)
    .await?;
    if input.lookup_only || android {
        tx.commit().await?;
        return Ok(ok(
            json!({"grant":null,"upload":null,"state":"lookup_miss"}),
        ));
    }
    // Requests abandoned before any Storage transfer must not permanently exhaust a user's queue.
    sqlx::query("DELETE FROM background_artwork_requests WHERE requested_at<? AND NOT EXISTS(SELECT 1 FROM background_artwork_objects b WHERE b.source_digest=background_artwork_requests.source_digest)")
        .bind(now-7*86_400_000).execute(&mut *tx).await?;
    let pending: i64=sqlx::query_scalar("SELECT count(*) FROM background_artwork_requests r WHERE requested_by=? AND NOT EXISTS(SELECT 1 FROM background_artwork_objects b WHERE b.source_digest=r.source_digest AND b.variant='upscaled')")
        .bind(&session.user.id).fetch_one(&mut *tx).await?;
    let existing: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM background_artwork_requests WHERE source_digest=?)",
    )
    .bind(&input.source_digest)
    .fetch_one(&mut *tx)
    .await?;
    if !existing && pending >= MAX_PENDING_PER_USER {
        return Ok(ok(
            json!({"grant":null,"upload":null,"state":"pending_limit"}),
        ));
    }
    sqlx::query("INSERT INTO background_artwork_requests(source_digest,requested_by,requested_at) VALUES (?,?,?) ON CONFLICT(source_digest) DO UPDATE SET requested_at=excluded.requested_at")
        .bind(&input.source_digest).bind(&session.user.id).bind(now).execute(&mut *tx).await?;
    let (upload, status) = if image(&mut tx, &input.source_digest, "original", now)
        .await?
        .is_none()
    {
        let upload = upload_ticket(
            &mut tx,
            &state,
            &session,
            UploadSpec {
                key: &input.source_digest,
                digest: &input.source_digest,
                size: input.size_bytes,
                scope: BACKGROUND_SOURCE_SCOPE,
                lease_until: 0,
            },
            now,
        )
        .await?;
        let state = if upload.is_some() {
            "needs_original"
        } else {
            "storage_unavailable"
        };
        (upload, state)
    } else {
        (None, "waiting_for_worker")
    };
    tx.commit().await?;
    Ok(ok(json!({"grant":null,"upload":upload,"state":status})))
}

async fn claim(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    worker(&mut tx, &session).await?;
    let key:Option<String>=sqlx::query_scalar(
        "SELECT r.source_digest FROM background_artwork_requests r
         WHERE r.lease_until<=?1
         AND EXISTS(SELECT 1 FROM background_artwork_objects b JOIN storage_objects o ON o.node_id=b.node_id AND o.object_key=b.object_key
           JOIN storage_nodes n ON n.id=b.node_id WHERE b.source_digest=r.source_digest AND b.variant='original'
           AND o.status='ready' AND o.generation=n.generation AND n.enabled=1 AND n.revoked_at IS NULL AND n.forgotten=0 AND n.last_heartbeat>?2)
         AND NOT EXISTS(SELECT 1 FROM background_artwork_objects b JOIN storage_objects o ON o.node_id=b.node_id AND o.object_key=b.object_key
           JOIN storage_nodes n ON n.id=b.node_id WHERE b.source_digest=r.source_digest AND b.variant='upscaled'
           AND o.status='ready' AND o.generation=n.generation AND n.enabled=1 AND n.revoked_at IS NULL AND n.forgotten=0)
         ORDER BY r.requested_at DESC,r.source_digest LIMIT 1")
        .bind(now).bind(now-GRANT_TTL_MS).fetch_optional(&mut *tx).await?;
    let Some(key) = key else {
        return Ok(ok(json!({"job":null})));
    };
    let Some(media) = image(&mut tx, &key, "original", now).await? else {
        return Ok(ok(json!({"job":null})));
    };
    let lease = now + LEASE_MS;
    sqlx::query(
        "UPDATE background_artwork_requests SET lease_device=?,lease_until=? WHERE source_digest=?",
    )
    .bind(&session.device_id)
    .bind(lease)
    .bind(&key)
    .execute(&mut *tx)
    .await?;
    let grant = read_ticket(&state, &session, &key, media, now)?;
    tx.commit().await?;
    Ok(ok(
        json!({"job":{"source_digest":key,"lease_until":lease,"grant":grant}}),
    ))
}

async fn check_lease(
    tx: &mut Transaction<'_, Sqlite>,
    key: &str,
    device: &str,
    lease: i64,
    now: i64,
) -> Result<(), AuthFailure> {
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM background_artwork_requests WHERE source_digest=? AND lease_device=? AND lease_until=? AND lease_until>?)")
        .bind(key).bind(device).bind(lease).bind(now).fetch_one(&mut **tx).await?;
    if !allowed {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(())
}

async fn result_ticket(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<ResultInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !valid_bytes(&input.source_digest, 1)
        || !valid_bytes(&input.digest, input.size_bytes)
        || input.source_digest == input.digest
    {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin().await?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    worker(&mut tx, &session).await?;
    check_lease(
        &mut tx,
        &input.source_digest,
        &session.device_id,
        input.lease_until,
        now,
    )
    .await?;
    let ticket = upload_ticket(
        &mut tx,
        &state,
        &session,
        UploadSpec {
            key: &input.source_digest,
            digest: &input.digest,
            size: input.size_bytes,
            scope: BACKGROUND_RESULT_SCOPE,
            lease_until: input.lease_until,
        },
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(ok(json!({"upload":ticket})))
}

async fn verify(
    tx: &mut Transaction<'_, Sqlite>,
    state: &StorageState,
    headers: &HeaderMap,
    input: &Redemption,
    now: i64,
) -> Result<UploadGrant, AuthFailure> {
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
    if !matches!(
        grant.scope.as_str(),
        BACKGROUND_SOURCE_SCOPE | BACKGROUND_RESULT_SCOPE
    ) || grant.node_id != node
        || grant.generation != input.generation
        || grant.expires_at_ms <= now
        || grant.expires_at_ms > now + GRANT_TTL_MS
        || grant.entity_kind != "background"
        || !valid_bytes(&grant.entity_id, 1)
        || !valid_bytes(&grant.digest, grant.size_bytes)
        || (grant.scope == BACKGROUND_SOURCE_SCOPE && grant.entity_id != grant.digest)
    {
        return Err(AuthFailure::Forbidden);
    }
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id JOIN devices d ON d.id=s.device_id AND d.user_id=s.user_id WHERE s.id=? AND s.user_id=? AND s.device_id=? AND s.revoked_at IS NULL AND s.expires_at>? AND s.access_expires_at>? AND d.revoked_at IS NULL AND u.status='active' AND (?=0 OR (u.role='admin' AND d.platform='windows' AND s.desktop_authorized=1))) AND NOT EXISTS(SELECT 1 FROM storage_deletions WHERE node_id=? AND completed_at IS NULL)")
        .bind(&grant.session_id).bind(&grant.user_id).bind(&grant.device_id).bind(now).bind(now)
        .bind(grant.scope==BACKGROUND_RESULT_SCOPE).bind(&node).fetch_one(&mut **tx).await?;
    if !allowed {
        return Err(AuthFailure::Forbidden);
    }
    if grant.scope == BACKGROUND_RESULT_SCOPE {
        check_lease(tx, &grant.entity_id, &grant.device_id, grant.revision, now).await?;
    }
    Ok(grant)
}

async fn authorize(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Redemption>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    verify(
        &mut tx,
        &state,
        &headers,
        &input,
        now_ms().ok_or(AuthFailure::Unavailable)?,
    )
    .await?;
    tx.commit().await?;
    Ok(ok(json!({"authorized":true})))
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
    ) || !(1..=BACKGROUND_MAX_SIDE).contains(&input.width)
        || !(1..=BACKGROUND_MAX_SIDE).contains(&input.height)
    {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let grant = verify(&mut tx, &state, &headers, &input.claim, now).await?;
    let variant = if grant.scope == BACKGROUND_SOURCE_SCOPE {
        "original"
    } else {
        "upscaled"
    };
    if variant == "upscaled" && input.mime_type != "image/webp" {
        return Err(AuthFailure::Validation);
    }
    let changed=sqlx::query("INSERT INTO storage_objects(node_id,object_key,size_bytes,generation,status,verified_at) VALUES(?,?,?,?,'ready',?) ON CONFLICT(node_id,object_key) DO UPDATE SET generation=excluded.generation,status='ready',verified_at=excluded.verified_at WHERE storage_objects.size_bytes=excluded.size_bytes")
        .bind(&grant.node_id).bind(&grant.digest).bind(grant.size_bytes as i64).bind(grant.generation).bind(now).execute(&mut *tx).await?.rows_affected();
    if changed != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    sqlx::query("INSERT INTO background_artwork_objects(source_digest,variant,node_id,object_key,mime_type,width,height) VALUES(?,?,?,?,?,?,?) ON CONFLICT(source_digest,variant,node_id) DO UPDATE SET object_key=excluded.object_key,mime_type=excluded.mime_type,width=excluded.width,height=excluded.height")
        .bind(&grant.entity_id).bind(variant).bind(&grant.node_id).bind(&grant.digest).bind(&input.mime_type).bind(input.width).bind(input.height).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(ok(json!({"stored":true})))
}
