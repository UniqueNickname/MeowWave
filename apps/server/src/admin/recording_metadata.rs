use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, Path, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::AdminState;
use crate::{
    auth::{idempotency_key, local_peer, now_ms, require_admin, AuthFailure},
    catalog::manual_metadata,
    operations::{audit, digest_of, replay_guard, respond, save_receipt},
};

const ACTION: &str = "recording_metadata";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    revision: i64,
    edit: manual_metadata::Edit,
}

pub(super) async fn get(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let view = manual_metadata::read(&mut tx, &id.to_string()).await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(serde_json::to_value(view).map_err(|_| AuthFailure::Unavailable)?),
    ))
}

pub(super) async fn put(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Change>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let target = id.to_string();
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let request = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(change) = input.map_err(|_| AuthFailure::Validation)?;
    if change.revision <= 0 {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let body = serde_json::to_value(&change).map_err(|_| AuthFailure::Unavailable)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        ACTION,
        &target,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let view =
        manual_metadata::apply(&mut tx, &target, change.revision, change.edit, &actor, now).await?;
    audit(
        &mut tx,
        &actor,
        "update_recording_metadata",
        ACTION,
        &target,
        &request,
        now,
    )
    .await?;
    let response = serde_json::to_value(view).map_err(|_| AuthFailure::Unavailable)?;
    let digest = digest_of(ACTION, &target, &body)?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        ACTION,
        &target,
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}
