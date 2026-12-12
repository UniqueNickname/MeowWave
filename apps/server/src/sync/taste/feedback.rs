use axum::extract::{rejection::PathRejection, Path};
use uuid::Uuid;

use super::*;
use crate::catalog::resolve_track;

pub(in crate::sync) async fn record_less_like_this(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    update(peer, sync, headers, path, true).await
}

pub(in crate::sync) async fn undo_less_like_this(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    update(peer, sync, headers, path, false).await
}

async fn update(
    peer: SocketAddr,
    sync: Arc<SyncState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    active: bool,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(recording) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = sync.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *tx, &headers).await?;
    let recording = resolve_track(&mut tx, &recording.to_string())
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    let statement = if active {
        "INSERT INTO taste_recording_feedback VALUES (?, ?) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM taste_recording_feedback WHERE user_id = ? AND recording_id = ?"
    };
    sqlx::query(statement)
        .bind(account.user_id)
        .bind(recording.id.to_string())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        axum::http::StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}
