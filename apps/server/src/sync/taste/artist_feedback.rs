use axum::extract::{rejection::PathRejection, Path};
use uuid::Uuid;

use super::*;

async fn resolve_artist(
    db: &mut SqliteConnection,
    id: &str,
) -> Result<Option<String>, AuthFailure> {
    if let Ok(id) = Uuid::parse_str(id) {
        let artist = sqlx::query_scalar("SELECT id FROM artists WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(db)
            .await?;
        return artist.map(Some).ok_or(AuthFailure::ArtistNotFound);
    }
    if !(1..=20).contains(&id.len())
        || id.starts_with('0')
        || !id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(AuthFailure::Validation);
    }
    Ok(
        sqlx::query_scalar("SELECT artist_id FROM discovery_artist_identities WHERE discovery_id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub(in crate::sync) async fn get_artist_feedback(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = sync.database.begin().await?;
    let account = require_active(&mut *tx, &headers).await?;
    let active = if let Some(artist) = resolve_artist(&mut tx, &id).await? {
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM disliked_artists WHERE user_id = ? AND artist_id = ?)",
        )
        .bind(account.user_id)
        .bind(artist)
        .fetch_one(&mut *tx)
        .await?
    } else {
        false
    };
    tx.commit().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "active": active })),
    )
        .into_response())
}

pub(in crate::sync) async fn set_artist_feedback(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    update(peer, sync, headers, path, true).await
}

pub(in crate::sync) async fn remove_artist_feedback(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    update(peer, sync, headers, path, false).await
}

async fn update(
    peer: SocketAddr,
    sync: Arc<SyncState>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    active: bool,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = sync.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *tx, &headers).await?;
    let artist = resolve_artist(&mut tx, &id)
        .await?
        .ok_or(AuthFailure::ArtistNotFound)?;
    let statement = if active {
        "INSERT INTO disliked_artists VALUES (?, ?) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM disliked_artists WHERE user_id = ? AND artist_id = ?"
    };
    sqlx::query(statement)
        .bind(account.user_id)
        .bind(artist)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        axum::http::StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}
