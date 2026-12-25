//! External download workers: claim an audio job from the shared queue, run
//! their own search plan, then PUT the bytes to the main Storage. The main
//! node reassigns the job to itself and completes it under its own lease.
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

use super::{
    nodes::authenticate_node,
    queue::{claim_job, expire_leases, gate, Kind, LEASE_MS},
    StorageState,
};
use crate::auth::{local_peer, now_ms, AuthFailure};
use crate::operations::respond;

// A worker download is bounded by network speed and file size, so the ticket
// outlives the short job lease; the fence still invalidates stale tickets.
const TTL_MS: i64 = 1_800_000;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/download/claim", post(claim))
        .route("/v1/storage/download/receive", post(receive))
}

#[derive(Serialize, Deserialize)]
struct DownloadClaims {
    scope: String,
    job_id: String,
    fence: i64,
    node_id: String,
    generation: i64,
    policy_revision: i64,
    expires_at_ms: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimInput {
    generation: i64,
    policy_revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiveInput {
    generation: i64,
    ticket: String,
}

#[derive(sqlx::FromRow)]
struct PolicyRow {
    disk_budget_bytes: i64,
}

async fn claim(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<ClaimInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let gate = gate(&mut tx, &node, input.policy_revision, now).await?;
    expire_leases(&mut tx, now).await?;
    let job = claim_job(&mut tx, &node, input.generation, Kind::Audio, &gate, now).await?;
    let Some(job) = job else {
        tx.commit().await?;
        return Ok(respond(
            StatusCode::OK,
            Some(json!({"job": null, "download": null})),
        ));
    };
    let endpoint: Option<String> = sqlx::query_scalar(
        "SELECT endpoint FROM storage_nodes
         WHERE forgotten = 0 AND role = 'builtin' AND enabled = 1 AND revoked_at IS NULL
         ORDER BY id LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(endpoint) = endpoint else {
        return Err(AuthFailure::SyncConflict);
    };
    let claims = DownloadClaims {
        scope: "audio:download".to_owned(),
        job_id: job.id.clone(),
        fence: job.fence,
        node_id: node,
        generation: input.generation,
        policy_revision: gate.revision,
        expires_at_ms: now + TTL_MS,
    };
    let payload = serde_json::to_vec(&claims).map_err(|_| AuthFailure::Unavailable)?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "job": job,
            "policy_revision": gate.revision,
            "download": {
                "endpoint": endpoint,
                "ticket": state.grant.sign_storage(&payload)
            }
        })),
    ))
}

async fn receive(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<ReceiveInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.ticket.len() > 4096 {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let payload = state
        .grant
        .verify_storage(&input.ticket)
        .ok_or(AuthFailure::Forbidden)?;
    let claims: DownloadClaims =
        serde_json::from_slice(&payload).map_err(|_| AuthFailure::Forbidden)?;
    if claims.scope != "audio:download"
        || claims.expires_at_ms <= now
        || claims.expires_at_ms > now + TTL_MS
    {
        return Err(AuthFailure::Forbidden);
    }
    gate(&mut tx, &node, claims.policy_revision, now).await?;
    // Takeover only while the worker's lease is still the current one: an
    // expired lease was already moved to retry by the next claim.
    let updated: Option<(String, i64)> = sqlx::query_as(
        "UPDATE storage_jobs SET status = 'running', fence = fence + 1,
            node_id = ?1, lease_generation = ?2, lease_until = ?3, error_code = NULL
         WHERE id = ?4 AND status = 'running' AND node_id = ?5 AND fence = ?6
           AND lease_generation = ?7 AND lease_until > ?8 AND kind = 'audio'
         RETURNING id, fence",
    )
    .bind(&node)
    .bind(input.generation)
    .bind(now + LEASE_MS)
    .bind(&claims.job_id)
    .bind(&claims.node_id)
    .bind(claims.fence)
    .bind(claims.generation)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((job_id, fence)) = updated else {
        return Err(AuthFailure::SyncConflict);
    };
    let policy: PolicyRow =
        sqlx::query_as("SELECT disk_budget_bytes FROM storage_policy WHERE singleton = 1")
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "job_id": job_id,
            "fence": fence,
            "policy_revision": claims.policy_revision,
            "disk_budget_bytes": policy.disk_budget_bytes
        })),
    ))
}
