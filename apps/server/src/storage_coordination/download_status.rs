//! A normal download's terminal state, scoped to its durable operation.
use super::StorageState;
use crate::{
    auth::{local_peer, require_active, ActiveAccount, AuthFailure},
    operations::respond,
};
use axum::{
    extract::{rejection::PathRejection, ConnectInfo, Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use serde::Serialize;
use serde_json::json;
use sqlx::SqliteConnection;
use std::{net::SocketAddr, sync::Arc};
use uuid::Uuid;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new().route("/v1/storage/downloads/{op_id}", get(status))
}

pub(super) async fn remember(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    op_id: Uuid,
    recording: &str,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO storage_download_operations(user_id,device_id,op_id,recording_id)
      VALUES(?,?,?,?) ON CONFLICT(user_id,device_id,op_id) DO NOTHING",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(op_id.to_string())
    .bind(recording)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow, Serialize)]
struct JobStatus {
    status: String,
    error_code: Option<String>,
}

async fn status(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(op_id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    let account = require_active(&mut *tx, &headers).await?;
    let job:Option<JobStatus>=sqlx::query_as(
        "WITH RECURSIVE linked(id) AS (
           SELECT recording_id FROM storage_download_operations WHERE user_id=?1 AND device_id=?2 AND op_id=?3
           UNION SELECT r.merged_to FROM recordings r JOIN linked l ON l.id=r.id WHERE r.merged_to IS NOT NULL
         )
         SELECT j.status,j.error_code FROM storage_jobs j JOIN linked l ON l.id=j.recording_id
         WHERE j.kind IN ('resolve','audio') AND j.quality_profile='original'
         ORDER BY CASE WHEN j.status IN ('queued','running','retry') THEN 0 ELSE 1 END,
                  j.created_at DESC,j.id DESC LIMIT 1")
      .bind(&account.user_id).bind(&account.device_id).bind(op_id.to_string())
      .fetch_optional(&mut *tx).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"job":job}))))
}
