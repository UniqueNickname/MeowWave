use serde_json::json;
use sqlx::Connection;

use super::{cache, AuthClient, AuthError, Playlist, Uuid};
use crate::auth::Session;

pub(super) async fn remove(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    base_version: i64,
) -> Result<Playlist, AuthError> {
    if base_version < 1 {
        return Err(AuthError::ValidationFailed);
    }
    let playlist_id = playlist_id.to_string();
    let operation_id = operation_id.to_string();
    let item_id = item_id.to_string();
    let payload = json!({ "action": "remove", "item_id": item_id }).to_string();
    let mut database = cache::open(state, session).await?;
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let saved: Option<(String, String, i64, String)> =
        sqlx::query_as("SELECT kind, entity_id, base_version, payload FROM outbox WHERE op_id = ?")
            .bind(&operation_id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(cache::storage_error)?;
    if let Some((kind, entity_id, version, previous)) = saved {
        if kind != "playlist_item"
            || entity_id != playlist_id
            || version != base_version
            || previous != payload
        {
            return Err(AuthError::SyncConflict);
        }
    } else {
        let playlist = cache::projected_playlist(&mut transaction, &playlist_id).await?;
        if playlist.revision != base_version {
            return Err(AuthError::SyncConflict);
        }
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM cached_entities WHERE kind = 'playlist_item' AND entity_id = ?
             AND json_extract(payload, '$.playlist_id') = ?)",
        ).bind(&item_id).bind(&playlist_id).fetch_one(&mut *transaction).await.map_err(cache::storage_error)?;
        if !exists {
            return Err(AuthError::SyncConflict);
        }
        sqlx::query(
            "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
                     VALUES (?, 'playlist_item', ?, ?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(operation_id)
        .bind(&playlist_id)
        .bind(base_version)
        .bind(payload)
        .execute(&mut *transaction)
        .await
        .map_err(cache::storage_error)?;
    }
    // The local view derives visibility from pending rows, so the queue and projection cannot diverge.
    let playlist = cache::projected_playlist(&mut transaction, &playlist_id).await?;
    transaction.commit().await.map_err(cache::storage_error)?;
    Ok(playlist)
}
