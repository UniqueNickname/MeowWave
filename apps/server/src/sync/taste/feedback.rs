use axum::extract::{rejection::PathRejection, Path};
use meowwave_native_music::discovery_id::{Entity, ScopedProvider};
use uuid::Uuid;

use super::*;
use crate::catalog::resolve_track;

pub(in crate::sync) async fn get_less_like_this(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    request(peer, sync, headers, RecordingKey::Catalog(id), None).await
}

pub(in crate::sync) async fn record_less_like_this(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    request(peer, sync, headers, RecordingKey::Catalog(id), Some(true)).await
}

pub(in crate::sync) async fn undo_less_like_this(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    request(peer, sync, headers, RecordingKey::Catalog(id), Some(false)).await
}

pub(in crate::sync) async fn get_discovery_feedback(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    request(peer, sync, headers, RecordingKey::Discovery(id), None).await
}

pub(in crate::sync) async fn record_discovery_feedback(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    request(peer, sync, headers, RecordingKey::Discovery(id), Some(true)).await
}

pub(in crate::sync) async fn undo_discovery_feedback(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    request(
        peer,
        sync,
        headers,
        RecordingKey::Discovery(id),
        Some(false),
    )
    .await
}

enum RecordingKey {
    Catalog(Uuid),
    Discovery(String),
}

async fn discovery_recording(
    db: &mut SqliteConnection,
    id: &str,
) -> Result<Option<String>, AuthFailure> {
    let entity = Entity::Track;
    if !entity.valid(id) {
        return Err(AuthFailure::Validation);
    }
    let provider = match entity.scoped(id) {
        Some(ScopedProvider::Bandcamp) => "bandcamp",
        Some(ScopedProvider::Netease) => "netease",
        Some(ScopedProvider::Khinsider) => "khinsider",
        Some(ScopedProvider::Monochrome) => "monochrome",
        None => "deezer",
    };
    let candidates: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT entity_id FROM metadata_evidence
         WHERE kind='recording' AND field='metadata' AND origin=?
         AND json_extract(value, '$.discovery_id')=? LIMIT 17",
    )
    .bind(provider)
    .bind(id)
    .fetch_all(&mut *db)
    .await?;
    if candidates.len() > 16 {
        return Err(AuthFailure::Conflict);
    }
    let mut result = None;
    for candidate in candidates {
        let recording = resolve_track(db, &candidate)
            .await?
            .ok_or(AuthFailure::Conflict)?;
        let canonical = recording.id.to_string();
        if result
            .as_ref()
            .is_some_and(|existing| *existing != canonical)
        {
            return Err(AuthFailure::Conflict);
        }
        result = Some(canonical);
    }
    Ok(result)
}

async fn request(
    peer: SocketAddr,
    sync: Arc<SyncState>,
    headers: HeaderMap,
    key: RecordingKey,
    change: Option<bool>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = if change.is_some() {
        sync.database.begin_with("BEGIN IMMEDIATE").await?
    } else {
        sync.database.begin().await?
    };
    let account = require_active(&mut *tx, &headers).await?;
    let recording = match key {
        RecordingKey::Catalog(id) => Some(
            resolve_track(&mut tx, &id.to_string())
                .await?
                .ok_or(AuthFailure::TrackNotFound)?
                .id
                .to_string(),
        ),
        RecordingKey::Discovery(id) => discovery_recording(&mut tx, &id).await?,
    };
    if let Some(active) = change {
        let statement = if active {
            "INSERT INTO taste_recording_feedback VALUES (?, ?) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM taste_recording_feedback WHERE user_id = ? AND recording_id = ?"
        };
        sqlx::query(statement)
            .bind(account.user_id)
            .bind(recording.ok_or(AuthFailure::TrackNotFound)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok((
            axum::http::StatusCode::NO_CONTENT,
            [(header::CACHE_CONTROL, "no-store")],
        )
            .into_response());
    }
    let active = if let Some(id) = &recording {
        sqlx::query_scalar::<_,bool>(
            "SELECT EXISTS(SELECT 1 FROM taste_recording_feedback WHERE user_id=? AND recording_id=?)",
        )
        .bind(account.user_id)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
    } else {
        false
    };
    tx.commit().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"recording_id":recording,"active":active})),
    )
        .into_response())
}
