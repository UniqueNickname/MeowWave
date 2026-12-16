use sqlx::Connection;

use super::{
    cache, known_playlist_revision, AuthClient, AuthError, ItemEdit, Playlist, PlaylistInsert,
    Session, Uuid,
};

pub(in crate::library::playlists) async fn remove(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    base_version: i64,
) -> Result<Playlist, AuthError> {
    enqueue(
        state,
        session,
        playlist_id,
        operation_id,
        base_version,
        ItemEdit::Remove { item_id },
    )
    .await
}

pub(in crate::library::playlists) async fn insert(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    input: PlaylistInsert,
) -> Result<Playlist, AuthError> {
    enqueue(
        state,
        session,
        playlist_id,
        operation_id,
        input.base_version,
        ItemEdit::Insert {
            item_id: input.item_id,
            recording_id: input.recording_id,
        },
    )
    .await
}

pub(in crate::library::playlists) async fn move_item(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    after_item_id: Option<Uuid>,
    base_version: i64,
) -> Result<Playlist, AuthError> {
    if after_item_id == Some(item_id) {
        return Err(AuthError::ValidationFailed);
    }
    enqueue(
        state,
        session,
        playlist_id,
        operation_id,
        base_version,
        ItemEdit::Move {
            item_id,
            after_item_id,
        },
    )
    .await
}

pub(in crate::library::playlists::outbox) async fn enqueue(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
    edit: ItemEdit,
) -> Result<Playlist, AuthError> {
    if base_version < 1 {
        return Err(AuthError::ValidationFailed);
    }
    let playlist_id = playlist_id.to_string();
    let operation_id = operation_id.to_string();
    let payload = serde_json::to_string(&edit).map_err(|_| AuthError::SyncStorageUnavailable)?;
    let insertion = matches!(edit, ItemEdit::Insert { .. });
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
            || (matches!(edit, ItemEdit::Remove { .. }) && version < base_version)
            || previous != payload
        {
            return Err(AuthError::SyncConflict);
        }
    } else {
        let playlist = cache::projected_playlist(&mut transaction, &playlist_id).await?;
        if playlist.revision != base_version || playlist.creation_status.is_some() {
            return Err(AuthError::SyncConflict);
        }
        let valid: bool = match edit {
            ItemEdit::Remove { item_id } => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM cached_entities WHERE kind = 'playlist_item' AND entity_id = ?
                 AND json_extract(payload, '$.playlist_id') = ?)",
            ).bind(item_id.to_string()).bind(&playlist_id).fetch_one(&mut *transaction).await,
            ItemEdit::Insert { item_id, recording_id } => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM cached_entities WHERE kind = 'recording' AND entity_id = ?)
                 AND NOT EXISTS(SELECT 1 FROM cached_entities WHERE kind = 'playlist_item' AND entity_id = ?)",
            ).bind(recording_id.to_string()).bind(item_id.to_string()).fetch_one(&mut *transaction).await,
            ItemEdit::Move { item_id, after_item_id } => sqlx::query_scalar(
                "SELECT count(*) = 1 + (?3 IS NOT NULL) FROM visible_playlist_items
                 WHERE json_extract(payload, '$.playlist_id') = ?1 AND entity_id IN (?2, ?3)",
            ).bind(&playlist_id).bind(item_id.to_string()).bind(after_item_id.map(|id| id.to_string()))
                .fetch_one(&mut *transaction).await,
        }.map_err(cache::storage_error)?;
        if !valid {
            return Err(AuthError::SyncConflict);
        }
        let revision =
            known_playlist_revision(&mut transaction, &playlist_id, base_version).await?;
        let saved = sqlx::query(
            "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
                     VALUES (?, 'playlist_item', ?, ?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(operation_id)
        .bind(&playlist_id)
        .bind(revision)
        .bind(payload)
        .execute(&mut *transaction)
        .await
        .map_err(cache::storage_error)?;
        if insertion && saved.rows_affected() != 1 {
            return Err(AuthError::SyncConflict);
        }
    }
    let playlist = cache::projected_playlist(&mut transaction, &playlist_id).await?;
    transaction.commit().await.map_err(cache::storage_error)?;
    Ok(playlist)
}
