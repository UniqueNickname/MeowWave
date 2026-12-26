use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Sqlite, Transaction};

use super::StorageState;
use crate::auth::{idempotency_key, local_peer, now_ms, require_admin, AuthFailure};
use crate::operations::{audit, digest_of, replay_guard, respond, save_receipt};

#[derive(Deserialize, Serialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    auto_fill_enabled: bool,
    revision: i64,
    disk_budget_bytes: i64,
    max_concurrent_jobs: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache_limit_bytes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache_ttl_ms: Option<i64>,
}

pub(super) async fn require_owner(
    transaction: &mut Transaction<'_, Sqlite>,
    headers: &HeaderMap,
) -> Result<(String, String), AuthFailure> {
    let (actor, device) = require_admin(&mut **transaction, headers).await?;
    // The bootstrap account, not any subsequently promoted administrator,
    // owns the global storage policy. Missing/deleted owner fails closed.
    let owner: bool = sqlx::query_scalar(
        "SELECT EXISTS(
             SELECT 1 FROM (
                 SELECT actor_id FROM audit_log
                 WHERE action = 'bootstrap_admin' AND target_kind = 'user'
                   AND outcome = 'success'
                 ORDER BY created_at, id LIMIT 1
             ) WHERE actor_id = ?
         )",
    )
    .bind(&actor)
    .fetch_one(&mut **transaction)
    .await?;
    if !owner {
        return Err(AuthFailure::Forbidden);
    }
    Ok((actor, device))
}

fn policy_json(policy: Policy) -> Result<Value, AuthFailure> {
    serde_json::to_value(policy).map_err(|_| AuthFailure::Unavailable)
}

pub(super) async fn get_policy(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = state.database.begin().await?;
    require_owner(&mut transaction, &headers).await?;
    let policy: Policy = sqlx::query_as(
         "SELECT p.auto_fill_enabled,p.revision,p.disk_budget_bytes,p.max_concurrent_jobs,
           c.limit_bytes AS cache_limit_bytes,c.ttl_ms AS cache_ttl_ms
         FROM storage_policy p CROSS JOIN storage_cache_policy c WHERE p.singleton=1 AND c.singleton=1",
    )
    .fetch_one(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::OK, Some(policy_json(policy)?)))
}

pub(super) async fn update_policy(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Policy>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.revision <= 0
        || input.disk_budget_bytes <= 0
        || input.disk_budget_bytes > 9_007_199_254_740_991
        || !(1..=16).contains(&input.max_concurrent_jobs)
        || input
            .cache_limit_bytes
            .is_some_and(|x| !(0..=input.disk_budget_bytes).contains(&x))
        || input
            .cache_ttl_ms
            .is_some_and(|x| !(60000..=2592000000).contains(&x))
    {
        return Err(AuthFailure::Validation);
    }
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_owner(&mut transaction, &headers).await?;
    let action = "storage_policy_update";
    let digest = digest_of(action, "global", &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        action,
        "global",
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value));
    }

    let changed = sqlx::query(
        "UPDATE storage_policy SET auto_fill_enabled = ?, disk_budget_bytes = ?,
             max_concurrent_jobs = ?, revision = revision + 1
         WHERE singleton = 1 AND revision = ?",
    )
    .bind(input.auto_fill_enabled)
    .bind(input.disk_budget_bytes)
    .bind(input.max_concurrent_jobs)
    .bind(input.revision)
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    sqlx::query(
        "UPDATE storage_cache_policy SET limit_bytes=min(coalesce(?1,limit_bytes),?2),
      ttl_ms=coalesce(?3,ttl_ms), revision=revision+1 WHERE singleton=1",
    )
    .bind(input.cache_limit_bytes)
    .bind(input.disk_budget_bytes)
    .bind(input.cache_ttl_ms)
    .execute(&mut *transaction)
    .await?;
    let policy:Policy=sqlx::query_as(
        "SELECT p.auto_fill_enabled,p.revision,p.disk_budget_bytes,p.max_concurrent_jobs,
          c.limit_bytes AS cache_limit_bytes,c.ttl_ms AS cache_ttl_ms
         FROM storage_policy p CROSS JOIN storage_cache_policy c WHERE p.singleton=1 AND c.singleton=1")
         .fetch_one(&mut *transaction).await?;
    audit(
        &mut transaction,
        &actor,
        "update_storage_policy",
        "storage_policy",
        "global",
        &request_id,
        now,
    )
    .await?;
    let response = policy_json(policy)?;
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        action,
        "global",
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}
