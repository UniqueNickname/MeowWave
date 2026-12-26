//! Bounded, lease-scoped display telemetry; never grants permission to publish.
use super::{authenticate_node, target, Lease, StorageState};
use crate::{
    auth::{local_peer, now_ms, AuthFailure},
    operations::respond,
};
use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use meowwave_native_music::{source_statistics::StorageProgressStage, MusicProvider};
use serde::Deserialize;
use std::{net::SocketAddr, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    lease: Lease,
    provider: MusicProvider,
    stage: StorageProgressStage,
    bytes: Option<u64>,
}

pub(super) async fn record(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !super::super::queue::valid_lease(&input.lease.job_id, input.lease.fence) {
        return Err(AuthFailure::Validation);
    }
    let bytes = input
        .bytes
        .map(i64::try_from)
        .transpose()
        .map_err(|_| AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, input.lease.generation).await?;
    let current = target(&mut tx, &input.lease, &node, now).await?;
    if !matches!(current.kind.as_str(), "audio" | "resolve") {
        return Err(AuthFailure::SyncConflict);
    }
    sqlx::query("INSERT INTO storage_job_progress(job_id,fence,provider,stage,bytes,updated_at) VALUES(?,?,?,?,?,?)
        ON CONFLICT(job_id) DO UPDATE SET fence=excluded.fence,provider=excluded.provider,
        stage=excluded.stage,bytes=excluded.bytes,updated_at=excluded.updated_at")
        .bind(&input.lease.job_id).bind(input.lease.fence).bind(input.provider.as_str())
        .bind(input.stage.as_str()).bind(bytes).bind(now).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(serde_json::json!({"recorded":true})),
    ))
}
