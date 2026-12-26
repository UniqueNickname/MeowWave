use serde::{Deserialize, Serialize};
use sqlx::{Connection, SqliteConnection};
use tauri::State;

use super::super::{cache, profile_path, AuthClient, AuthError, Uuid};

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct RenameConflict {
    pub(in crate::library::playlists::outbox) op_id: String,
    pub(in crate::library::playlists::outbox) title: Option<String>,
    pub(in crate::library::playlists::outbox) server_title: Option<String>,
    pub(in crate::library::playlists::outbox) description: Option<String>,
    pub(in crate::library::playlists::outbox) server_description: Option<String>,
    pub(in crate::library::playlists::outbox) cover: Option<String>,
    pub(in crate::library::playlists::outbox) server_cover: Option<String>,
    pub(in crate::library::playlists::outbox) current_revision: Option<i64>,
    pub(in crate::library::playlists::outbox) can_retry: bool,
}

#[tauri::command]
pub(crate) async fn playlist_rename_conflicts(
    state: State<'_, AuthClient>,
) -> Result<Vec<RenameConflict>, AuthError> {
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
    read_rename_conflicts(&mut database).await
}

pub(crate) async fn read_rename_conflicts(
    database: &mut SqliteConnection,
) -> Result<Vec<RenameConflict>, AuthError> {
    sqlx::query_as(
        "SELECT blocked.op_id, json_extract(latest.payload, '$.title') AS title,
                json_extract(latest.payload, '$.description') AS description,
                json_extract(p.payload, '$.description') AS server_description,
                json_extract(latest.payload, '$.cover') AS cover,
                json_extract(p.payload, '$.cover') AS server_cover,
                json_extract(p.payload, '$.title') AS server_title, p.version AS current_revision,
                coalesce(p.version > blocked.base_version, 0) AS can_retry
         FROM outbox blocked
         JOIN local_playlist_metadata latest USING (entity_id)
         LEFT JOIN cached_entities p ON p.kind = 'playlist' AND p.entity_id = blocked.entity_id
         WHERE blocked.kind = 'playlist_edit' AND blocked.state = 'conflict'
         ORDER BY blocked.local_seq",
    )
    .fetch_all(database)
    .await
    .map_err(cache::storage_error)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RenameResolution {
    Discard,
    Retry,
}

#[tauri::command]
pub(crate) async fn resolve_playlist_rename(
    state: State<'_, AuthClient>,
    operation_id: Uuid,
    action: RenameResolution,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let _run = state
        .work
        .snapshot
        .try_lock()
        .map_err(|_| AuthError::SyncConflict)?;
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut database = cache::open(&state, session).await?;
    resolve_rename(&mut database, operation_id, action, revision).await
}

pub(crate) async fn resolve_rename(
    database: &mut SqliteConnection,
    operation_id: Uuid,
    action: RenameResolution,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let (sequence, entity, base, payload, cached_revision): (i64, String, i64, String, Option<i64>) =
        sqlx::query_as(
            "SELECT blocked.local_seq, blocked.entity_id, blocked.base_version, latest.payload, p.version
             FROM outbox blocked
             JOIN local_playlist_metadata latest USING (entity_id)
             LEFT JOIN cached_entities p ON p.kind = 'playlist' AND p.entity_id = blocked.entity_id
             WHERE blocked.kind = 'playlist_edit' AND blocked.state = 'conflict' AND blocked.op_id = ?",
        )
        .bind(operation_id.to_string())
        .fetch_optional(&mut *transaction)
        .await
        .map_err(cache::storage_error)?
        .ok_or(AuthError::SyncConflict)?;
    if cached_revision != revision {
        return Err(AuthError::SyncConflict);
    }
    let retry = matches!(action, RenameResolution::Retry);
    if retry {
        let revision = revision
            .filter(|version| *version > base)
            .ok_or(AuthError::SyncConflict)?;
        // Keep the blocked edit's place ahead of later playlist item edits.
        sqlx::query(
            "UPDATE outbox SET op_id = ?, payload = ?, base_version = ?, state = 'pending',
                               conflict_revision = NULL
             WHERE local_seq = ?",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(payload)
        .bind(revision)
        .bind(sequence)
        .execute(&mut *transaction)
        .await
        .map_err(cache::storage_error)?;
    }
    sqlx::query(
        "DELETE FROM outbox WHERE kind = 'playlist_edit' AND entity_id = ?
         AND state IN ('pending', 'conflict') AND (NOT ? OR local_seq <> ?)",
    )
    .bind(entity)
    .bind(retry)
    .bind(sequence)
    .execute(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    transaction.commit().await.map_err(cache::storage_error)
}
