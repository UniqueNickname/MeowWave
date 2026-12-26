use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, Path, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{admin::require_owner, StorageState};
use crate::auth::{
    fresh_token, idempotency_key, local_peer, now_ms, token_hash, valid_token, AuthFailure,
};
use crate::operations::{audit, digest_of, replay_guard, respond, save_receipt};

const PAIRING_TTL_MS: i64 = 300_000;
pub(super) const HEARTBEAT_TTL_MS: i64 = 60_000;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PairingInput {
    node_id: Uuid,
    endpoint: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

fn trusted_endpoint(endpoint: &str) -> Option<String> {
    if endpoint.len() > 2048 {
        return None;
    }
    let url = reqwest::Url::parse(endpoint).ok()?;
    let host = url.host_str()?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return None;
    }
    match url.scheme() {
        "https" => Some(url.to_string()),
        "http" if matches!(host, "localhost" | "127.0.0.1" | "[::1]") => Some(url.to_string()),
        _ => None,
    }
}

fn valid_role(role: &str) -> bool {
    matches!(role, "builtin" | "external")
}

pub(super) fn valid_display_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

// Capabilities contain dependency flags, platform details and supported
// sources. Only known keys are accepted so typos cannot slip through.
fn valid_capabilities(value: &serde_json::Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let dependencies = ["ffmpeg", "ffprobe", "ytdlp", "flacora"];
    let details = ["platform", "architecture", "version"];
    if !object.keys().all(|key| {
        dependencies.contains(&key.as_str()) || details.contains(&key.as_str()) || key == "sources"
    }) {
        return false;
    }
    for key in dependencies {
        if let Some(flag) = object.get(key) {
            if !flag.is_boolean() {
                return false;
            }
        }
    }
    for key in details {
        if object
            .get(key)
            .is_some_and(|value| !value.as_str().is_some_and(valid_display_name))
        {
            return false;
        }
    }
    match object.get("sources") {
        Some(sources) => sources
            .as_array()
            .is_some_and(|items| items.iter().all(|item| item.is_string())),
        None => true,
    }
}

pub(super) async fn create_pairing(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<PairingInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let endpoint = trusted_endpoint(&input.endpoint).ok_or(AuthFailure::Validation)?;
    let role = input.role.as_deref().unwrap_or("builtin");
    if !valid_role(role) {
        return Err(AuthFailure::Validation);
    }
    let display_name = input.display_name.as_deref();
    if display_name.is_some_and(|name| !valid_display_name(name)) {
        return Err(AuthFailure::Validation);
    }
    let node = input.node_id.to_string();
    let body =
        json!({"node_id": node, "endpoint": endpoint, "role": role, "display_name": display_name});
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_owner(&mut tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let action = "storage_pairing_create";
    let digest = digest_of(action, &node, &body)?;
    if let Some((status, value)) = replay_guard(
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
        return Ok(respond(status, value));
    }
    let token = fresh_token()?;
    sqlx::query("DELETE FROM storage_pairings WHERE expires_at <= ? OR node_id = ?")
        .bind(now)
        .bind(&node)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO storage_pairings (token_hash, expires_at, node_id, endpoint, role, display_name)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(token_hash(&token))
    .bind(now + PAIRING_TTL_MS)
    .bind(&node)
    .bind(&endpoint)
    .bind(role)
    .bind(display_name)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        &actor,
        "storage_pairing_create",
        "storage_node",
        &node,
        &request_id,
        now,
    )
    .await?;
    let response = json!({
        "token": &*token,
        "expires_at_ms": now + PAIRING_TTL_MS,
    });
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request_id,
        action,
        &node,
        &digest,
        &response,
        StatusCode::CREATED,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::CREATED, Some(response)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PairInput {
    node_id: Uuid,
    token: String,
}

pub(super) async fn pair(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    input: Result<Json<PairInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let token = Zeroizing::new(input.token);
    if !valid_token(&token) {
        return Err(AuthFailure::Credentials);
    }
    let node = input.node_id.to_string();
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (endpoint, role, display_name): (String, String, Option<String>) = sqlx::query_as(
        "UPDATE storage_pairings SET used_at = ?
         WHERE token_hash = ? AND node_id = ? AND expires_at > ?
           AND used_at IS NULL AND endpoint IS NOT NULL
         RETURNING endpoint, role, display_name",
    )
    .bind(now)
    .bind(token_hash(&token))
    .bind(&node)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AuthFailure::Credentials)?;
    let credential = fresh_token()?;
    let generation: i64 = sqlx::query_scalar(
        "INSERT INTO storage_nodes (id, credential_hash, endpoint, generation, role, display_name)
         VALUES (?, ?, ?, 1, ?, ?)
         ON CONFLICT(id) DO UPDATE SET credential_hash = excluded.credential_hash,
             endpoint = excluded.endpoint, generation = storage_nodes.generation + 1,
             last_heartbeat = NULL, catchup_revision = NULL, enabled = 1, revoked_at = NULL,
             forgotten = 0,
             disk_total_bytes = NULL, disk_free_bytes = NULL, capabilities = NULL,
             role = excluded.role, display_name = excluded.display_name
         RETURNING generation",
    )
    .bind(&node)
    .bind(token_hash(&credential))
    .bind(endpoint)
    .bind(role)
    .bind(display_name)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "credential": &*credential,
            "generation": generation,
            "read_public_key": state.grant.storage_public_key(),
        })),
    ))
}

pub(super) async fn authenticate_node(
    tx: &mut Transaction<'_, Sqlite>,
    headers: &HeaderMap,
    generation: i64,
) -> Result<String, AuthFailure> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let (scheme, token) = values
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .ok_or(AuthFailure::Expired)?;
    if values.next().is_some() || !scheme.eq_ignore_ascii_case("Bearer") || !valid_token(token) {
        return Err(AuthFailure::Expired);
    }
    sqlx::query_scalar(
        "SELECT id FROM storage_nodes WHERE credential_hash = ? AND generation = ?
         AND enabled = 1 AND revoked_at IS NULL",
    )
    .bind(token_hash(token))
    .bind(generation)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AuthFailure::Expired)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Heartbeat {
    generation: i64,
    disk_total_bytes: i64,
    disk_free_bytes: i64,
    #[serde(default)]
    capabilities: Option<serde_json::Value>,
}

pub(super) async fn heartbeat(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Heartbeat>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.generation <= 0
        || input.disk_total_bytes < 0
        || !(0..=input.disk_total_bytes).contains(&input.disk_free_bytes)
    {
        return Err(AuthFailure::Validation);
    }
    let capabilities = match input.capabilities.as_ref() {
        Some(value) => {
            if !valid_capabilities(value) {
                return Err(AuthFailure::Validation);
            }
            let text = serde_json::to_string(value).map_err(|_| AuthFailure::Validation)?;
            if text.len() > 4096 {
                return Err(AuthFailure::Validation);
            }
            Some(text)
        }
        None => None,
    };
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (last_heartbeat, catchup_revision): (Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT last_heartbeat, catchup_revision FROM storage_nodes WHERE id = ?")
            .bind(&node)
            .fetch_one(&mut *tx)
            .await?;
    sqlx::query(
        "UPDATE storage_nodes SET last_heartbeat = ?, disk_total_bytes = ?, disk_free_bytes = ?,
            capabilities = ?
         WHERE id = ?",
    )
    .bind(now)
    .bind(input.disk_total_bytes)
    .bind(input.disk_free_bytes)
    .bind(capabilities)
    .bind(&node)
    .execute(&mut *tx)
    .await?;
    let policy: (bool, i64, i64, i64) = sqlx::query_as(
        "SELECT p.auto_fill_enabled, p.revision, p.disk_budget_bytes,
                min(p.max_concurrent_jobs, coalesce(n.max_concurrent_jobs, p.max_concurrent_jobs))
         FROM storage_policy p CROSS JOIN storage_nodes n WHERE p.singleton = 1 AND n.id = ?",
    )
    .bind(&node)
    .fetch_one(&mut *tx)
    .await?;
    if policy.0 && input.disk_free_bytes > 0 {
        let retry_terminal = catchup_revision != Some(policy.1)
            || last_heartbeat.is_none_or(|last| last <= now - HEARTBEAT_TTL_MS);
        super::plan::enqueue_missing(
            &mut tx,
            now,
            None,
            retry_terminal,
            super::PRIORITY_AUTO_DOWNLOAD,
        )
        .await?;
        if retry_terminal {
            sqlx::query("UPDATE storage_nodes SET catchup_revision = ? WHERE id = ?")
                .bind(policy.1)
                .bind(&node)
                .execute(&mut *tx)
                .await?;
        }
    }
    let source_policy = crate::source_policy::for_surface(
        &mut tx,
        meowwave_native_music::provider_registry::central::SourceSurface::Storage,
    )
    .await?;
    let cache_policy = super::online_cache::policy(&mut tx).await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "cache_policy":cache_policy,
            "auto_fill_enabled": policy.0,
            "revision": policy.1,
            "disk_budget_bytes": policy.2,
            "max_concurrent_jobs": policy.3,
            "source_policy": source_policy,
        })),
    ))
}

pub(super) async fn revoke(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    change_registration(source, state, headers, path, false).await
}

pub(super) async fn forget(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    change_registration(source, state, headers, path, true).await
}

async fn change_registration(
    source: SocketAddr,
    state: Arc<StorageState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    forget: bool,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(node) = path.map_err(|_| AuthFailure::Validation)?;
    let node = node.to_string();
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_owner(&mut tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let action = if forget {
        "storage_node_forget"
    } else {
        "storage_node_revoke"
    };
    let body = serde_json::Value::Null;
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
    if forget {
        let changed = sqlx::query(
            "UPDATE storage_nodes SET forgotten = 1
             WHERE id = ? AND enabled = 0 AND revoked_at IS NOT NULL AND forgotten = 0",
        )
        .bind(&node)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed != 1 {
            return Err(AuthFailure::SyncConflict);
        }
    } else {
        sqlx::query(
            "UPDATE storage_nodes SET enabled = 0, revoked_at = coalesce(revoked_at, ?)
             WHERE id = ?",
        )
        .bind(now)
        .bind(&node)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("DELETE FROM storage_pairings WHERE node_id = ?")
        .bind(&node)
        .execute(&mut *tx)
        .await?;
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
