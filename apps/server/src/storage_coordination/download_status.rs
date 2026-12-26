//! A download's status and live acquisition details, scoped to its durable operation.
use super::StorageState;
use crate::{
    auth::{local_peer, now_ms, require_active, ActiveAccount, AuthFailure},
    operations::respond,
};
use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, DefaultBodyLimit, Path, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::SqliteConnection;
use std::{net::SocketAddr, sync::Arc};
use uuid::Uuid;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/downloads/{op_id}", get(status))
        .route(
            "/v1/storage/downloads/status",
            post(batch).layer(DefaultBodyLimit::max(24 * 1024)),
        )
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
pub(super) struct JobStatus {
    status: String,
    error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
}

async fn job_status(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    op_id: Uuid,
    now: i64,
) -> Result<Option<JobStatus>, AuthFailure> {
    Ok(sqlx::query_as(
        "WITH RECURSIVE linked(id) AS (
           SELECT recording_id FROM storage_download_operations WHERE user_id=?1 AND device_id=?2 AND op_id=?3
           UNION SELECT r.merged_to FROM recordings r JOIN linked l ON l.id=r.id WHERE r.merged_to IS NOT NULL
         )
         SELECT j.status,j.error_code,p.provider,p.stage,p.bytes FROM storage_jobs j JOIN linked l ON l.id=j.recording_id
         LEFT JOIN storage_job_progress p ON p.job_id=j.id AND p.fence=j.fence
              AND j.status='running' AND j.lease_until>?4
         WHERE j.kind IN ('resolve','audio') AND j.quality_profile='original'
         ORDER BY CASE WHEN j.status IN ('queued','running','retry') THEN 0 ELSE 1 END,
                  j.created_at DESC,j.id DESC LIMIT 1")
      .bind(&account.user_id).bind(&account.device_id).bind(op_id.to_string()).bind(now)
      .fetch_optional(db).await?)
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
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let job = job_status(&mut tx, &account, op_id, now).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"job":job}))))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchInput {
    op_ids: Vec<Uuid>,
}

async fn batch(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<BatchInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.op_ids.is_empty() || input.op_ids.len() > 512 {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin().await?;
    let account = require_active(&mut *tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    type Row = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "WITH RECURSIVE linked(op_id,id) AS (
           SELECT o.op_id,o.recording_id FROM storage_download_operations o
           JOIN json_each(?3) requested ON requested.value=o.op_id
           WHERE o.user_id=?1 AND o.device_id=?2
           UNION SELECT l.op_id,r.merged_to FROM recordings r JOIN linked l ON l.id=r.id
             WHERE r.merged_to IS NOT NULL
         ), ranked AS (
           SELECT l.op_id,j.status,j.error_code,p.provider,p.stage,p.bytes,
              row_number() OVER(PARTITION BY l.op_id ORDER BY
                CASE WHEN j.status IN ('queued','running','retry') THEN 0 ELSE 1 END,
                j.created_at DESC,j.id DESC) AS rank
           FROM linked l JOIN storage_jobs j ON j.recording_id=l.id
           LEFT JOIN storage_job_progress p ON p.job_id=j.id AND p.fence=j.fence
             AND j.status='running' AND j.lease_until>?4
           WHERE j.kind IN ('resolve','audio') AND j.quality_profile='original'
         ) SELECT op_id,status,error_code,provider,stage,bytes FROM ranked WHERE rank=1",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(serde_json::to_string(&input.op_ids).map_err(|_| AuthFailure::Validation)?)
    .bind(now)
    .fetch_all(&mut *tx)
    .await?;
    let jobs: std::collections::BTreeMap<_, _> = rows
        .into_iter()
        .map(|(op, status, error_code, provider, stage, bytes)| {
            (
                op,
                JobStatus {
                    status,
                    error_code,
                    provider,
                    stage,
                    bytes,
                },
            )
        })
        .collect();
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"jobs":jobs}))))
}
