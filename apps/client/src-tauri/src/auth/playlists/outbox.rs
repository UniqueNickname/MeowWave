use serde_json::json;
use sqlx::{Connection, SqliteConnection};

use super::{cache, send_remove, AuthClient, AuthError, Playlist, Uuid};
use crate::auth::{sync_snapshot::require_profile, Session, Url};

#[derive(sqlx::FromRow)]
struct PendingRemoval {
    local_seq: i64,
    op_id: String,
    playlist_id: String,
    item_id: String,
    base_version: i64,
}

pub(in crate::auth) async fn replay(
    state: &AuthClient,
    database: &mut SqliteConnection,
    origin: &Url,
    account: Uuid,
) -> Result<bool, AuthError> {
    let through: i64 = sqlx::query_scalar("SELECT coalesce(max(local_seq), 0) FROM outbox")
        .fetch_one(&mut *database)
        .await
        .map_err(cache::storage_error)?;
    let mut after = 0;
    let mut conflicted = std::collections::HashSet::new();
    while let Some(op) = sqlx::query_as::<_, PendingRemoval>(
        "SELECT local_seq, op_id, entity_id AS playlist_id, json_extract(payload, '$.item_id') AS item_id, base_version
         FROM outbox WHERE kind = 'playlist_item' AND state = 'pending'
         AND json_extract(payload, '$.action') = 'remove' AND local_seq > ? AND local_seq <= ?
         ORDER BY local_seq LIMIT 1",
    ).bind(after).bind(through).fetch_optional(&mut *database).await.map_err(cache::storage_error)? {
        after = op.local_seq;
        if conflicted.contains(&op.playlist_id) {
            continue;
        }
        let playlist_id = Uuid::parse_str(&op.playlist_id).map_err(|_| AuthError::SyncStorageUnavailable)?;
        let operation_id = Uuid::parse_str(&op.op_id).map_err(|_| AuthError::SyncStorageUnavailable)?;
        let item_id = Uuid::parse_str(&op.item_id).map_err(|_| AuthError::SyncStorageUnavailable)?;
        let mut current = state.session.lock().await;
        let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
        require_profile(session, origin, account)?;
        match send_remove(state, session, playlist_id, operation_id, item_id, op.base_version).await {
            Ok(playlist) => {
                if playlist.id != playlist_id || Some(playlist.revision) != op.base_version.checked_add(1) {
                    return Err(AuthError::UnexpectedResponse);
                }
                acknowledge(database, &op, playlist.revision).await?;
            }
            Err(AuthError::SyncConflict | AuthError::PlaylistNotFound) => {
                conflicted.insert(op.playlist_id);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(!conflicted.is_empty())
}

async fn acknowledge(
    database: &mut SqliteConnection,
    op: &PendingRemoval,
    revision: i64,
) -> Result<(), AuthError> {
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let updated = sqlx::query(
        "UPDATE outbox SET state = 'acknowledged', confirmed_revision = ?
                             WHERE local_seq = ? AND state = 'pending' AND base_version = ?",
    )
    .bind(revision)
    .bind(op.local_seq)
    .bind(op.base_version)
    .execute(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    if updated.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    // Later removals at this base have never been sent. This receipt advances their base by our own change.
    sqlx::query(
        "UPDATE outbox SET base_version = ?
                 WHERE entity_id = ? AND base_version = ? AND local_seq > ? AND state = 'pending'
                 AND kind = 'playlist_item' AND json_extract(payload, '$.action') = 'remove'",
    )
    .bind(revision)
    .bind(&op.playlist_id)
    .bind(op.base_version)
    .bind(op.local_seq)
    .execute(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    transaction.commit().await.map_err(cache::storage_error)
}

pub(in crate::auth) async fn prune_confirmed(
    database: &mut SqliteConnection,
) -> Result<(), AuthError> {
    sqlx::query("DELETE FROM outbox
                 WHERE state = 'acknowledged' AND kind = 'playlist_item' AND json_extract(payload, '$.action') = 'remove'
                   AND NOT EXISTS (
                       SELECT 1 FROM cached_entities item WHERE item.kind = 'playlist_item'
                       AND item.entity_id = json_extract(outbox.payload, '$.item_id')
                       AND json_extract(item.payload, '$.playlist_id') = outbox.entity_id
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM cached_entities playlist WHERE playlist.kind = 'playlist'
                       AND playlist.entity_id = outbox.entity_id AND playlist.version < outbox.confirmed_revision
                   )")
        .execute(database).await.map_err(cache::storage_error)?;
    Ok(())
}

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
