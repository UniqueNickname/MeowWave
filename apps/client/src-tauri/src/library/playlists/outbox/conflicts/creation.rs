use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use tauri::State;

use super::super::{cache, profile_path, AuthClient, AuthError, Uuid};

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct CreationConflict {
    pub(in crate::library::playlists::outbox) op_id: String,
    pub(in crate::library::playlists::outbox) title: String,
    pub(in crate::library::playlists::outbox) server_title: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CreationResolution {
    Discard,
    Retry,
}

#[tauri::command]
pub(crate) async fn playlist_creation_conflicts(
    state: State<'_, AuthClient>,
) -> Result<Vec<CreationConflict>, AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let path = profile_path(&state.data_root, &session.origin, session.user.id)?;
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(Vec::new());
    }
    let mut database = cache::open(&state, session).await?;
    read_creation_conflicts(&mut database).await
}

pub(crate) async fn read_creation_conflicts(
    database: &mut SqliteConnection,
) -> Result<Vec<CreationConflict>, AuthError> {
    sqlx::query_as(
        "SELECT o.op_id, json_extract(o.payload, '$.title') AS title,
                json_extract(p.payload, '$.title') AS server_title
         FROM outbox o LEFT JOIN cached_entities p ON p.kind = 'playlist' AND p.entity_id = o.entity_id
         WHERE o.kind = 'playlist_create' AND o.state = 'conflict' ORDER BY o.local_seq",
    ).fetch_all(database).await.map_err(cache::storage_error)
}

#[tauri::command]
pub(crate) async fn resolve_playlist_creation(
    state: State<'_, AuthClient>,
    operation_id: Uuid,
    action: CreationResolution,
) -> Result<(), AuthError> {
    let _run = state
        .work
        .snapshot
        .try_lock()
        .map_err(|_| AuthError::SyncConflict)?;
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut database = cache::open(&state, session).await?;
    resolve_creation(&mut database, operation_id, action).await
}

pub(crate) async fn resolve_creation(
    database: &mut SqliteConnection,
    operation_id: Uuid,
    action: CreationResolution,
) -> Result<(), AuthError> {
    let operation = operation_id.to_string();
    let result = match action {
        CreationResolution::Discard => sqlx::query(
            "DELETE FROM outbox WHERE kind = 'playlist_create' AND state = 'conflict' AND op_id = ?",
        ).bind(operation).execute(database).await,
        CreationResolution::Retry => sqlx::query(
            "UPDATE outbox SET entity_id = ?, op_id = ?, state = 'pending', base_version = 0,
                               confirmed_entity_id = NULL, confirmed_revision = NULL, conflict_revision = NULL
             WHERE kind = 'playlist_create' AND state = 'conflict' AND op_id = ?",
        ).bind(Uuid::new_v4().to_string()).bind(Uuid::new_v4().to_string())
            .bind(operation).execute(database).await,
    }.map_err(cache::storage_error)?;
    if result.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    Ok(())
}
