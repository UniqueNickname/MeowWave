use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use meowwave_native_music::provider_registry::central::{
    definitions, validate_rules, SourceOperation, SourceRule, SourceSurface,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::AdminState;
use crate::{
    auth::{idempotency_key, local_peer, now_ms, require_admin, AuthFailure},
    operations::{audit, digest_of, replay_guard, respond, save_receipt},
    source_policy::{load, snapshot},
};
use meowwave_native_music::hitmos_policy;

const SCOPE: &str = "source_policy";
const GLOBAL: &str = "global";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    version: i64,
    rules: Vec<SourceRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hitmos_mirrors: Option<Vec<String>>,
}

pub(super) async fn get(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let (version, rules) = load(&mut tx).await?;
    let mirrors = crate::source_policy::mirrors(&mut tx)
        .await?
        .unwrap_or_else(|| hitmos_policy::HOSTS.map(String::from).to_vec());
    tx.commit().await?;
    let registry = definitions();
    let effective = snapshot(version, &rules, &registry, None);
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "hitmos_mirrors": mirrors, "hitmos_hosts": hitmos_policy::HOSTS,
            "version": version, "rules": rules, "registry": registry, "effective": effective.rules,
        })),
    ))
}

pub(super) async fn put(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<Change>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let request = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(mut change) = input.map_err(|_| AuthFailure::Validation)?;
    if change.version <= 0
        || change
            .hitmos_mirrors
            .as_deref()
            .is_some_and(|hosts| !hitmos_policy::valid(hosts))
    {
        return Err(AuthFailure::Validation);
    }
    validate_rules(&change.rules, &definitions()).map_err(|_| AuthFailure::Validation)?;
    change.rules.sort_by_key(|r| (r.operation, r.source));
    let body = serde_json::to_value(&change).map_err(|_| AuthFailure::Unavailable)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        SCOPE,
        GLOBAL,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let (current_version, current_rules) = load(&mut tx).await?;
    if current_version != change.version {
        return Err(AuthFailure::SyncConflict);
    }
    let registry = definitions();
    let storage_audio = |rules: &[SourceRule]| {
        snapshot(
            current_version,
            rules,
            &registry,
            Some(SourceSurface::Storage),
        )
        .rules
        .into_iter()
        .filter(|rule| rule.operation == SourceOperation::Download)
        .collect::<Vec<_>>()
    };
    let mirrors_changed = change.hitmos_mirrors.is_some()
        && change.hitmos_mirrors != crate::source_policy::mirrors(&mut tx).await?;
    let storage_changed =
        mirrors_changed || storage_audio(&current_rules) != storage_audio(&change.rules);
    let hosts = change
        .hitmos_mirrors
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| AuthFailure::Unavailable)?;
    let overrides = serde_json::to_string(&change.rules).map_err(|_| AuthFailure::Unavailable)?;
    let next: i64 = sqlx::query_scalar(
        "UPDATE central_source_policy SET overrides = ?, hitmos_mirrors = coalesce(?, hitmos_mirrors), version = version + 1
         WHERE id = 1 AND version = ? RETURNING version",
    )
    .bind(overrides)
    .bind(hosts)
    .bind(change.version)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AuthFailure::SyncConflict)?;
    if storage_changed {
        // Existing acquisition claims/renewals already compare this revision.
        // Do not expose a new central projection on an unchanged lease.
        sqlx::query("UPDATE storage_policy SET revision = revision + 1 WHERE singleton = 1")
            .execute(&mut *tx)
            .await?;
    }
    audit(
        &mut tx,
        &actor,
        "update_source_policy",
        SCOPE,
        GLOBAL,
        &request,
        now,
    )
    .await?;
    let response = json!({ "version": next });
    let digest = digest_of(SCOPE, GLOBAL, &body)?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        SCOPE,
        GLOBAL,
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}
