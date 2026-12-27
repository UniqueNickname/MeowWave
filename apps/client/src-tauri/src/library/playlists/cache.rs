use std::collections::HashMap;

use serde::de::DeserializeOwned;
use sqlx::{Connection, Transaction};

use super::{
    AuthClient, AuthError, ItemsPage, Playlist, PlaylistContents, PlaylistItem, PlaylistPage, Uuid,
    ITEM_PAGE_SIZE, PAGE_SIZE,
};
use crate::{
    auth::Session,
    library::profile_db::{open_database, profile_path},
};

pub(super) use crate::library::profile_db::open_offline_database as open;

const PREFIX: &str = "cache:";

pub(super) fn is_local(cursor: Option<&str>) -> bool {
    cursor.is_some_and(|cursor| cursor.starts_with(PREFIX))
}

pub(super) fn can_fallback<T>(result: &Result<T, AuthError>) -> bool {
    result
        .as_ref()
        .is_err_and(|error| error.permits_offline_fallback())
}

pub(super) async fn list(
    state: &AuthClient,
    session: &Session,
    cursor: Option<&str>,
) -> Result<PlaylistPage, AuthError> {
    let mut database = open(state, session).await?;
    let mut transaction = database.begin().await.map_err(storage_error)?;
    load_list(&mut transaction, cursor).await
}

pub(super) async fn pending_list(
    state: &AuthClient,
    session: &Session,
) -> Result<Option<PlaylistPage>, AuthError> {
    let Ok(mut database) = open(state, session).await else {
        return Ok(None);
    };
    let mut transaction = database.begin().await.map_err(storage_error)?;
    let (drafts, deletions_with_snapshot): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM local_playlist_creations)
             OR EXISTS(SELECT 1 FROM local_playlist_edits),
             EXISTS(SELECT 1 FROM local_playlist_deletions)
             AND EXISTS(SELECT 1 FROM sync_state WHERE scope='library')",
    )
    .fetch_one(&mut *transaction)
    .await
    .map_err(storage_error)?;
    if drafts || deletions_with_snapshot {
        return load_list(&mut transaction, None).await.map(Some);
    }
    Ok(None)
}

/// Before the first snapshot a queued deletion must not replace the rest of
/// the online library with an empty list. Keep filtering across online pages.
pub(super) async fn hide_pending_deletions(
    state: &AuthClient,
    session: &Session,
    page: &mut PlaylistPage,
) -> Result<(), AuthError> {
    if page.items.is_empty() || !session.can_read_offline() {
        return Ok(());
    }
    let database_path = profile_path(&state.data_root, &session.origin, session.user.id)?;
    if !database_path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(());
    }
    let mut database = open_database(&database_path).await?;
    let ids: Vec<_> = page.items.iter().map(|playlist| playlist.id).collect();
    let json = serde_json::to_string(&ids).map_err(|_| AuthError::UnexpectedResponse)?;
    let hidden: Vec<String> = sqlx::query_scalar(
        "SELECT d.entity_id FROM local_playlist_deletions d
         JOIN json_each(?) j ON j.value=d.entity_id",
    )
    .bind(json)
    .fetch_all(&mut database)
    .await
    .map_err(storage_error)?;
    page.items
        .retain(|playlist| !hidden.contains(&playlist.id.to_string()));
    Ok(())
}

async fn load_list(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    cursor: Option<&str>,
) -> Result<PlaylistPage, AuthError> {
    let page = LocalPage::load(transaction, "playlists", cursor, &[]).await?;
    let mut rows: Vec<Playlist> = sqlx::query_scalar::<_, String>(
        "SELECT payload FROM playlist_cards
         ORDER BY json_extract(payload, '$.creation_status') IS NULL, entity_id LIMIT ? OFFSET ?",
    )
    .bind(PAGE_SIZE + 1)
    .bind(page.offset)
    .fetch_all(&mut **transaction)
    .await
    .map_err(storage_error)?
    .into_iter()
    .map(decode)
    .collect::<Result<_, _>>()?;
    let next_cursor = page.next(&mut rows, PAGE_SIZE);
    Ok(PlaylistPage {
        items: rows,
        next_cursor,
        cached: true,
    })
}

pub(super) async fn items(
    state: &AuthClient,
    session: &Session,
    id: Uuid,
    version: Option<i64>,
    cursor: Option<&str>,
) -> Result<PlaylistContents, AuthError> {
    let mut database = open(state, session).await?;
    let mut transaction = database.begin().await.map_err(storage_error)?;
    load_items(&mut transaction, id, version, cursor).await
}

pub(super) async fn pending_items(
    state: &AuthClient,
    session: &Session,
    id: Uuid,
    version: Option<i64>,
) -> Result<Option<PlaylistContents>, AuthError> {
    if !session.can_read_offline() {
        return Ok(None);
    }
    let path = profile_path(&state.data_root, &session.origin, session.user.id)?;
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(None);
    }
    let mut database = open_database(&path).await?;
    let mut transaction = database.begin().await.map_err(storage_error)?;
    let has_pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pending_playlist_removals WHERE playlist_id = ?1)
             OR EXISTS(SELECT 1 FROM pending_playlist_insertions WHERE playlist_id = ?1)
             OR EXISTS(SELECT 1 FROM local_playlist_creations WHERE entity_id = ?1)
             OR EXISTS(SELECT 1 FROM local_playlist_edits WHERE entity_id = ?1)
             OR EXISTS(SELECT 1 FROM local_playlist_deletions WHERE entity_id = ?1)
             OR EXISTS(SELECT 1 FROM outbox WHERE kind = 'playlist_item' AND entity_id = ?1
                       AND state IN ('pending', 'acknowledged') AND json_extract(payload, '$.action') = 'move')",
    )
    .bind(id.to_string())
    .fetch_one(&mut *transaction)
    .await
    .map_err(storage_error)?;
    if has_pending {
        return load_items(&mut transaction, id, version, None)
            .await
            .map(Some);
    }
    Ok(None)
}

async fn load_items(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    id: Uuid,
    version: Option<i64>,
    cursor: Option<&str>,
) -> Result<PlaylistContents, AuthError> {
    let id = id.to_string();
    let order_edits: Vec<OrderEdit> = sqlx::query_as(
        "SELECT json_extract(payload, '$.item_id') AS item, json_extract(payload, '$.after_item_id') AS anchor,
                json_extract(payload, '$.action') = 'insert' AS insertion
         FROM outbox WHERE kind = 'playlist_item' AND entity_id = ? AND state IN ('pending', 'acknowledged')
           AND json_extract(payload, '$.action') IN ('insert', 'move') ORDER BY local_seq",
    ).bind(&id).fetch_all(&mut **transaction).await.map_err(storage_error)?;
    let pending_moves = order_edits.iter().any(|edit| !edit.insertion);
    let page = LocalPage::load(transaction, &id, cursor, &order_edits).await?;
    let playlist = projected_playlist(transaction, &id).await?;
    if version.is_some_and(|version| version != playlist.revision) {
        return Err(AuthError::SyncConflict);
    }
    let payloads = if pending_moves {
        reordered_page(transaction, &id, &order_edits, page.offset).await?
    } else {
        sqlx::query_scalar::<_, String>(
            "SELECT payload FROM visible_playlist_items
         WHERE json_extract(payload, '$.playlist_id') = ?
         ORDER BY sort_position, entity_id LIMIT ? OFFSET ?",
        )
        .bind(&id)
        .bind(ITEM_PAGE_SIZE + 1)
        .bind(page.offset)
        .fetch_all(&mut **transaction)
        .await
        .map_err(storage_error)?
    };
    let mut rows: Vec<PlaylistItem> = payloads.into_iter().map(decode).collect::<Result<_, _>>()?;
    let next_cursor = page.next(&mut rows, ITEM_PAGE_SIZE);
    for (index, row) in rows.iter_mut().enumerate() {
        if pending_moves || playlist.pending_insertions > 0 {
            row.position = page.offset as u64 + index as u64;
        }
        row.recording = sqlx::query_scalar::<_, String>(
            "WITH RECURSIVE chain(id) AS (
                SELECT ? UNION SELECT json_extract(e.payload, '$.recording_id')
                FROM cached_entities e JOIN chain ON e.entity_id = chain.id WHERE e.kind = 'recording_redirect'
             )
             SELECT coalesce(m.payload,e.payload) FROM chain JOIN cached_entities e ON e.entity_id = chain.id
             LEFT JOIN playlist_audio_matches m ON m.requested_id=e.entity_id WHERE e.kind = 'recording'",
        ).bind(row.recording_id.to_string()).fetch_optional(&mut **transaction)
            .await.map_err(storage_error)?.map(decode).transpose()?;
    }
    Ok(PlaylistContents {
        playlist,
        page: ItemsPage {
            items: rows,
            next_cursor,
        },
        cached: true,
        pending_moves,
    })
}

#[derive(serde::Serialize, sqlx::FromRow)]
struct OrderEdit {
    item: String,
    anchor: Option<String>,
    insertion: bool,
}

async fn reordered_page(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    id: &str,
    edits: &[OrderEdit],
    offset: i64,
) -> Result<Vec<String>, AuthError> {
    // Keep hidden removals in the order until paging. An earlier move may still refer to one.
    let base: Vec<String> = sqlx::query_scalar(
        "SELECT entity_id FROM cached_entities WHERE kind = 'playlist_item'
         AND json_extract(payload, '$.playlist_id') = ? ORDER BY json_extract(payload, '$.position'), entity_id",
    ).bind(id).fetch_all(&mut **transaction).await.map_err(storage_error)?;
    let mut order: Vec<&str> = base.iter().map(String::as_str).collect();
    for edit in edits {
        let current = order.iter().position(|id| *id == edit.item);
        if edit.insertion {
            if current.is_none() {
                order.insert(0, &edit.item);
            }
        } else if let Some(current) = current {
            let target = match edit.anchor.as_deref() {
                None => 0,
                Some(anchor) => match order.iter().position(|id| *id == anchor) {
                    Some(index) => index + 1,
                    None => continue,
                },
            };
            order.remove(current);
            order.insert(target - usize::from(current < target), &edit.item);
        }
    }
    let mut visible: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
        "SELECT entity_id, payload FROM visible_playlist_items WHERE json_extract(payload, '$.playlist_id') = ?",
    ).bind(id).fetch_all(&mut **transaction).await.map_err(storage_error)?.into_iter().collect();
    Ok(order
        .into_iter()
        .filter_map(|id| visible.remove(id))
        .skip(offset as usize)
        .take(ITEM_PAGE_SIZE as usize + 1)
        .collect())
}

pub(super) async fn projected_playlist(
    transaction: &mut Transaction<'_, sqlx::Sqlite>,
    id: &str,
) -> Result<Playlist, AuthError> {
    decode(
        sqlx::query_scalar("SELECT payload FROM playlist_cards WHERE entity_id = ?")
            .bind(id)
            .fetch_optional(&mut **transaction)
            .await
            .map_err(storage_error)?
            .ok_or(AuthError::PlaylistNotFound)?,
    )
}

struct LocalPage {
    tag: Uuid,
    offset: i64,
}

impl LocalPage {
    async fn load(
        database: &mut Transaction<'_, sqlx::Sqlite>,
        scope: &str,
        cursor: Option<&str>,
        order_edits: &[OrderEdit],
    ) -> Result<Self, AuthError> {
        let creations: Vec<(String, String)> = sqlx::query_as(
            "SELECT op_id, creation_status FROM local_playlist_creations
             WHERE ?1 = 'playlists' OR entity_id = ?1 ORDER BY entity_id",
        )
        .bind(scope)
        .fetch_all(&mut **database)
        .await
        .map_err(storage_error)?;
        let snapshot: Option<String> =
            sqlx::query_scalar("SELECT cursor FROM sync_state WHERE scope = 'library'")
                .fetch_optional(&mut **database)
                .await
                .map_err(storage_error)?;
        if snapshot.is_none() && creations.is_empty() {
            return Err(AuthError::ServerUnreachable);
        }
        let metadata: Vec<(i64, String)> = sqlx::query_as(
            "SELECT local_seq, metadata_status FROM local_playlist_edits
             WHERE ?1 = 'playlists' OR entity_id = ?1 ORDER BY entity_id",
        )
        .bind(scope)
        .fetch_all(&mut **database)
        .await
        .map_err(storage_error)?;
        let deletions: Vec<String> = sqlx::query_scalar(
            "SELECT op_id FROM local_playlist_deletions
             WHERE ?1 = 'playlists' OR entity_id = ?1 ORDER BY entity_id",
        )
        .bind(scope)
        .fetch_all(&mut **database)
        .await
        .map_err(storage_error)?;
        let removals: Vec<(String, String)> = sqlx::query_as(
            "SELECT playlist_id, item_id FROM pending_playlist_removals
             WHERE ?1 = 'playlists' OR playlist_id = ?1 ORDER BY playlist_id, item_id",
        )
        .bind(scope)
        .fetch_all(&mut **database)
        .await
        .map_err(storage_error)?;
        let insertions: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT playlist_id, item_id, local_seq FROM pending_playlist_insertions
             WHERE ?1 = 'playlists' OR playlist_id = ?1 ORDER BY local_seq",
        )
        .bind(scope)
        .fetch_all(&mut **database)
        .await
        .map_err(storage_error)?;
        let projection = serde_json::to_vec(&(
            snapshot,
            scope,
            creations,
            metadata,
            deletions,
            removals,
            insertions,
            order_edits,
        ))
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        let tag = Uuid::new_v5(&Uuid::NAMESPACE_URL, &projection);
        let offset = match cursor {
            None => 0,
            Some(cursor) => {
                let (scope_tag, offset) = cursor
                    .strip_prefix(PREFIX)
                    .and_then(|value| value.split_once(':'))
                    .ok_or(AuthError::ValidationFailed)?;
                if Uuid::parse_str(scope_tag).ok() != Some(tag) {
                    return Err(AuthError::SyncConflict);
                }
                offset
                    .parse::<i64>()
                    .ok()
                    .filter(|offset| *offset > 0)
                    .ok_or(AuthError::ValidationFailed)?
            }
        };
        Ok(Self { tag, offset })
    }

    fn next<T>(&self, rows: &mut Vec<T>, size: i64) -> Option<String> {
        let more = rows.len() > size as usize;
        rows.truncate(size as usize);
        more.then(|| format!("{PREFIX}{}:{}", self.tag, self.offset + size))
    }
}

fn decode<T: DeserializeOwned>(payload: String) -> Result<T, AuthError> {
    serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable)
}

pub(super) fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

#[cfg(test)]
mod tests;

pub(super) async fn use_downloads(
    state: &AuthClient,
    session: &Session,
    items: &mut [PlaylistItem],
) -> Result<(), AuthError> {
    let path = profile_path(&state.data_root, &session.origin, session.user.id)?;
    if items.is_empty()
        || !path
            .try_exists()
            .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(());
    }
    let mut db = open_database(&path).await?;
    let ids: Vec<_> = items.iter().map(|item| item.recording_id).collect();
    let matches: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
        "SELECT requested_id, payload FROM playlist_audio_matches WHERE requested_id IN (SELECT value FROM json_each(?))",
    )
    .bind(serde_json::to_string(&ids).map_err(|_| AuthError::SyncStorageUnavailable)?)
    .fetch_all(&mut db)
    .await
    .map_err(storage_error)?
    .into_iter()
    .collect();
    for item in items {
        if let Some(payload) = matches.get(&item.recording_id.to_string()) {
            item.recording = Some(decode(payload.clone())?);
        }
    }
    Ok(())
}
