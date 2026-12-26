use serde_json::json;
use sqlx::Connection;

use super::{
    cache, known_playlist_revision, open_database, profile_path, AuthClient, AuthError,
    MetadataPatch, Playlist, PlaylistInput, PlaylistSyncStatus, Session, TitlePayload, Uuid,
};

pub(in crate::library::playlists) async fn create(
    state: &AuthClient,
    session: &Session,
    input: PlaylistInput,
    operation_id: Uuid,
) -> Result<Playlist, AuthError> {
    if !session.can_read_offline() {
        return Err(if session.has_offline_grant() {
            AuthError::AuthSessionExpired
        } else {
            AuthError::ServerUnreachable
        });
    }
    let path = profile_path(&state.data_root, &session.origin, session.user.id)?;
    let mut database = open_database(&path).await?;
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let id = input.id.to_string();
    let key = operation_id.to_string();
    let payload = json!(TitlePayload {
        title: input.title,
        description: input.description,
    })
    .to_string();
    sqlx::query(
        "INSERT INTO outbox (kind, entity_id, op_id, base_version, payload)
                 VALUES ('playlist_create', ?, ?, 0, ?) ON CONFLICT DO NOTHING",
    )
    .bind(&id)
    .bind(&key)
    .bind(&payload)
    .execute(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    let matches: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outbox WHERE kind = 'playlist_create'
                       AND entity_id = ? AND op_id = ? AND payload = ?)",
    )
    .bind(&id)
    .bind(key)
    .bind(payload)
    .fetch_one(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    if !matches {
        return Err(AuthError::SyncConflict);
    }
    let playlist = cache::projected_playlist(&mut transaction, &id).await?;
    transaction.commit().await.map_err(cache::storage_error)?;
    Ok(playlist)
}

pub(in crate::library) async fn delete(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
) -> Result<(), AuthError> {
    delete_checked(
        state,
        session,
        playlist_id,
        operation_id,
        base_version,
        false,
    )
    .await
}

// Only the authenticated playlist reader can provide this confirmation.
// Recheck the local projection under the same lock as the outbox insertion.
pub(in crate::library::playlists) async fn delete_confirmed(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
) -> Result<(), AuthError> {
    delete_checked(
        state,
        session,
        playlist_id,
        operation_id,
        base_version,
        true,
    )
    .await
}

async fn delete_checked(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
    online_confirmed: bool,
) -> Result<(), AuthError> {
    if base_version < 1 {
        return Err(AuthError::ValidationFailed);
    }
    let id = playlist_id.to_string();
    let operation = operation_id.to_string();
    let mut database = match cache::open(state, session).await {
        // The live playlist may have been saved before the first library sync.
        Err(AuthError::ServerUnreachable) if online_confirmed && session.can_read_offline() => {
            open_database(&profile_path(
                &state.data_root,
                &session.origin,
                session.user.id,
            )?)
            .await?
        }
        result => result?,
    };
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let saved: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, entity_id, state FROM outbox WHERE op_id = ?")
            .bind(&operation)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(cache::storage_error)?;
    if let Some((kind, entity, status)) = saved {
        if kind != "playlist_delete" || entity != id || status == "conflict" {
            return Err(AuthError::SyncConflict);
        }
        return Ok(());
    }
    match cache::projected_playlist(&mut transaction, &id).await {
        Ok(playlist) if playlist.revision == base_version && playlist.creation_status.is_none() => {
        }
        Ok(_) => return Err(AuthError::SyncConflict),
        Err(AuthError::PlaylistNotFound) if online_confirmed => {}
        Err(error) => return Err(error),
    }
    let blocked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outbox WHERE entity_id = ?
                       AND (kind = 'playlist_delete'
                       OR (state = 'conflict' AND kind IN ('playlist_edit', 'playlist_item'))))",
    )
    .bind(&id)
    .fetch_one(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    if blocked {
        return Err(AuthError::SyncConflict);
    }
    let revision = known_playlist_revision(&mut transaction, &id, base_version).await?;
    sqlx::query(
        "INSERT INTO outbox (kind, entity_id, op_id, base_version, payload)
         VALUES ('playlist_delete', ?, ?, ?, '{}')",
    )
    .bind(id)
    .bind(operation)
    .bind(revision)
    .execute(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    transaction.commit().await.map_err(cache::storage_error)
}

pub(in crate::library) async fn edit_metadata(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
    patch: MetadataPatch,
) -> Result<Playlist, AuthError> {
    if base_version < 1
        || (patch.title.is_none() && patch.description.is_none() && patch.cover.is_none())
        || patch
            .cover
            .as_ref()
            .is_some_and(|cover| cover != "auto" && Uuid::parse_str(cover).is_err())
        || patch.title.as_ref().is_some_and(|title| {
            title.trim().is_empty()
                || title.chars().count() > 200
                || title.chars().any(char::is_control)
        })
        || patch
            .description
            .as_ref()
            .is_some_and(|description| description.chars().count() > 2000)
    {
        return Err(AuthError::ValidationFailed);
    }
    let mut database = cache::open(state, session).await?;
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let id = playlist_id.to_string();
    let operation = operation_id.to_string();
    let payload = json!(patch).to_string();
    let saved: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, entity_id, payload FROM outbox WHERE op_id = ?")
            .bind(&operation)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(cache::storage_error)?;
    if let Some((kind, entity, body)) = saved {
        if kind != "playlist_edit" || entity != id || body != payload {
            return Err(AuthError::SyncConflict);
        }
    } else {
        let playlist = cache::projected_playlist(&mut transaction, &id).await?;
        if playlist.revision != base_version
            || playlist.creation_status.is_some()
            || matches!(playlist.metadata_status, Some(PlaylistSyncStatus::Conflict))
        {
            return Err(AuthError::SyncConflict);
        }
        let revision = known_playlist_revision(&mut transaction, &id, base_version).await?;
        sqlx::query(
            "INSERT INTO outbox (kind, entity_id, op_id, base_version, payload)
                     VALUES ('playlist_edit', ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(operation)
        .bind(revision)
        .bind(payload)
        .execute(&mut *transaction)
        .await
        .map_err(cache::storage_error)?;
    }
    let playlist = cache::projected_playlist(&mut transaction, &id).await?;
    transaction.commit().await.map_err(cache::storage_error)?;
    Ok(playlist)
}
