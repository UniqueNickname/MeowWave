use serde::Serialize;
use sqlx::SqliteConnection;
use tauri::State;

use super::super::{cache, AuthClient, AuthError, Uuid};

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct RemovalConflict {
    pub(in crate::library::playlists::outbox) op_id: String,
    pub(in crate::library::playlists::outbox) item_id: Option<String>,
    pub(in crate::library::playlists::outbox) action: String,
    pub(in crate::library::playlists::outbox) playlist_id: String,
    pub(in crate::library::playlists::outbox) playlist_title: Option<String>,
    pub(in crate::library::playlists::outbox) track_title: Option<String>,
    pub(in crate::library::playlists::outbox) current_revision: Option<i64>,
}

#[tauri::command]
pub(crate) async fn playlist_removal_conflicts(
    state: State<'_, AuthClient>,
) -> Result<Vec<RemovalConflict>, AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let path = crate::library::profile_db::profile_path(
        &state.data_root,
        &session.origin,
        session.user.id,
    )?;
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(Vec::new());
    }
    let mut database = cache::open(&state, session).await?;
    read_conflicts(&mut database).await
}

pub(crate) async fn read_conflicts(
    database: &mut SqliteConnection,
) -> Result<Vec<RemovalConflict>, AuthError> {
    sqlx::query_as(
        "SELECT o.op_id, json_extract(o.payload, '$.item_id') AS item_id, o.entity_id AS playlist_id,
                CASE WHEN o.kind = 'playlist_delete' THEN 'delete' ELSE json_extract(o.payload, '$.action') END AS action,
                json_extract(p.payload, '$.title') AS playlist_title,
                json_extract(r.payload, '$.title') AS track_title,
                CASE WHEN (o.kind = 'playlist_delete' OR item.entity_id IS NOT NULL)
                           AND p.version > o.base_version THEN p.version END AS current_revision
         FROM outbox o
         LEFT JOIN cached_entities p ON p.kind = 'playlist' AND p.entity_id = o.entity_id
         LEFT JOIN cached_entities item ON item.kind = 'playlist_item' AND item.entity_id = json_extract(o.payload, '$.item_id')
                   AND json_extract(item.payload, '$.playlist_id') = o.entity_id
         LEFT JOIN cached_entities r ON r.kind = 'recording' AND r.entity_id =
                   coalesce(json_extract(o.payload, '$.recording_id'), json_extract(item.payload, '$.recording_id'))
         WHERE o.state = 'conflict'
           AND (o.kind = 'playlist_delete'
                OR (o.kind = 'playlist_item' AND json_extract(o.payload, '$.action') IN ('insert', 'move', 'remove')))
         ORDER BY o.local_seq",
    ).fetch_all(database).await.map_err(cache::storage_error)
}

#[tauri::command]
pub(crate) async fn resolve_playlist_removal(
    state: State<'_, AuthClient>,
    operation_id: Uuid,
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
    resolve(&mut database, operation_id, revision).await
}

pub(crate) async fn resolve(
    database: &mut SqliteConnection,
    operation_id: Uuid,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let operation = operation_id.to_string();
    let result = if let Some(revision) = revision {
        sqlx::query("UPDATE outbox SET op_id = ?, base_version = ?, state = 'pending', conflict_revision = NULL
                     WHERE op_id = ? AND state = 'conflict' AND base_version < ?
                       AND EXISTS (SELECT 1 FROM cached_entities p WHERE p.kind = 'playlist'
                                   AND p.entity_id = outbox.entity_id AND p.version = ?)
                       AND (kind = 'playlist_delete'
                            OR (kind = 'playlist_item' AND json_extract(payload, '$.action') = 'remove'
                                AND EXISTS (SELECT 1 FROM cached_entities i WHERE i.kind = 'playlist_item'
                                            AND i.entity_id = json_extract(outbox.payload, '$.item_id')
                                            AND json_extract(i.payload, '$.playlist_id') = outbox.entity_id)))")
            .bind(Uuid::new_v4().to_string()).bind(revision).bind(operation).bind(revision).bind(revision)
            .execute(database).await
    } else {
        sqlx::query("DELETE FROM outbox WHERE op_id = ? AND state = 'conflict'
                     AND (kind = 'playlist_delete'
                          OR (kind = 'playlist_item' AND json_extract(payload, '$.action') IN ('insert', 'move', 'remove')))")
            .bind(operation).execute(database).await
    }.map_err(cache::storage_error)?;
    if result.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    Ok(())
}
