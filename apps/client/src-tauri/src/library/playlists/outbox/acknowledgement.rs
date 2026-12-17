use sqlx::SqliteConnection;

use super::{cache, AuthError, PendingEdit};

pub(in crate::library::playlists::outbox) async fn acknowledge(
    database: &mut SqliteConnection,
    op: &PendingEdit,
    revision: i64,
    confirmed_id: Option<&str>,
) -> Result<(), AuthError> {
    let updated = sqlx::query(
        "UPDATE outbox SET state = 'acknowledged', confirmed_revision = ?, confirmed_entity_id = ?
                             WHERE local_seq = ? AND state = 'pending' AND base_version = ? AND op_id = ?",
    )
    .bind(revision)
    .bind(confirmed_id)
    .bind(op.local_seq)
    .bind(op.base_version)
    .bind(&op.op_id)
    .execute(&mut *database)
    .await
    .map_err(cache::storage_error)?;
    if updated.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    // Later edits at this base have never been sent. Advance their base by our own change.
    sqlx::query(
        "UPDATE outbox SET base_version = ?
                 WHERE entity_id = ? AND base_version = ? AND local_seq > ? AND state = 'pending'
                 AND (kind = ?5 OR (kind IN ('playlist_edit', 'playlist_item', 'playlist_delete')
                            AND ?5 IN ('playlist_edit', 'playlist_item')))
                 AND (kind IN ('like', 'save_album', 'follow_artist', 'availability', 'playlist_edit', 'playlist_delete') OR json_extract(payload, '$.action') IN ('insert', 'move', 'remove'))",
    )
    .bind(revision)
    .bind(&op.id)
    .bind(op.base_version)
    .bind(op.local_seq)
    .bind(&op.kind)
    .execute(database)
    .await
    .map_err(cache::storage_error)?;
    Ok(())
}

pub(in crate::library::playlists::outbox) async fn acknowledge_listening(
    database: &mut SqliteConnection,
    op: &PendingEdit,
) -> Result<(), AuthError> {
    let updated = sqlx::query(
        "UPDATE playback_journal SET pending = 0
         WHERE pending = 1 AND event_id = ? AND device_id || '/' || event_id = ?",
    )
    .bind(&op.op_id)
    .bind(&op.id)
    .execute(&mut *database)
    .await
    .map_err(cache::storage_error)?;
    let removed = sqlx::query(
        "DELETE FROM outbox WHERE local_seq = ? AND op_id = ? AND kind = 'listening_event' AND state = 'pending'",
    )
    .bind(op.local_seq)
    .bind(&op.op_id)
    .execute(database)
    .await
    .map_err(cache::storage_error)?;
    if updated.rows_affected() != 1 || removed.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    Ok(())
}

pub(in crate::library) async fn prune_confirmed(
    database: &mut SqliteConnection,
) -> Result<(), AuthError> {
    sqlx::query(
        "DELETE FROM outbox WHERE state = 'acknowledged'
                 AND kind IN ('playlist_edit', 'playlist_delete')
                 AND entity_id IN (
                     SELECT d.entity_id FROM outbox d
                     WHERE d.kind = 'playlist_delete' AND d.state = 'acknowledged'
                       AND NOT EXISTS (SELECT 1 FROM cached_entities p
                                       WHERE p.kind = 'playlist' AND p.entity_id = d.entity_id)
                 )",
    )
    .execute(&mut *database)
    .await
    .map_err(cache::storage_error)?;
    sqlx::query("DELETE FROM outbox
                 WHERE state = 'acknowledged' AND kind = 'playlist_item'
                   AND (json_extract(payload, '$.action') IN ('insert', 'move')
                   OR (json_extract(payload, '$.action') = 'remove' AND NOT EXISTS (
                       SELECT 1 FROM cached_entities item WHERE item.kind = 'playlist_item'
                       AND item.entity_id = json_extract(outbox.payload, '$.item_id')
                       AND json_extract(item.payload, '$.playlist_id') = outbox.entity_id
                   )))
                   AND NOT EXISTS (
                       SELECT 1 FROM cached_entities playlist WHERE playlist.kind = 'playlist'
                       AND playlist.entity_id = outbox.entity_id AND playlist.version < outbox.confirmed_revision
                   )")
        .execute(&mut *database).await.map_err(cache::storage_error)?;
    sqlx::query("DELETE FROM outbox WHERE kind IN ('like', 'save_album', 'follow_artist', 'availability', 'playlist_create', 'playlist_edit') AND state = 'acknowledged'
                 AND EXISTS (SELECT 1 FROM cached_entities
                   WHERE kind = CASE WHEN outbox.kind IN ('playlist_create', 'playlist_edit') THEN 'playlist' ELSE outbox.kind END
                   AND entity_id = outbox.confirmed_entity_id AND version >= outbox.confirmed_revision)")
        .execute(database).await.map_err(cache::storage_error)?;
    Ok(())
}
