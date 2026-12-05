use std::collections::HashMap;

use serde::de::DeserializeOwned;
use sqlx::{Connection, Transaction};

use super::{
    AuthClient, AuthError, ItemsPage, Playlist, PlaylistContents, PlaylistItem, PlaylistPage, Uuid,
    PAGE_SIZE,
};
use crate::auth::{
    sync_snapshot::{open_database, profile_path},
    Session,
};

pub(super) use crate::auth::sync_snapshot::open_offline_database as open;

const PREFIX: &str = "cache:";

pub(super) fn is_local(cursor: Option<&str>) -> bool {
    cursor.is_some_and(|cursor| cursor.starts_with(PREFIX))
}

pub(super) fn can_fallback<T>(result: &Result<T, AuthError>) -> bool {
    result.as_ref().is_err_and(|error| error.is_unavailable())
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
    let any: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM local_playlist_creations)
             OR EXISTS(SELECT 1 FROM local_playlist_edits)
             OR EXISTS(SELECT 1 FROM local_playlist_deletions)",
    )
    .fetch_one(&mut *transaction)
    .await
    .map_err(storage_error)?;
    if any {
        return load_list(&mut transaction, None).await.map(Some);
    }
    Ok(None)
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
    let next_cursor = page.next(&mut rows);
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
    let path = profile_path(&state.data_root, &session.origin, session.user.id);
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
        .bind(PAGE_SIZE + 1)
        .bind(page.offset)
        .fetch_all(&mut **transaction)
        .await
        .map_err(storage_error)?
    };
    let mut rows: Vec<PlaylistItem> = payloads.into_iter().map(decode).collect::<Result<_, _>>()?;
    let next_cursor = page.next(&mut rows);
    for (index, row) in rows.iter_mut().enumerate() {
        if pending_moves || playlist.pending_insertions > 0 {
            row.position = page.offset as u64 + index as u64;
        }
        row.recording = sqlx::query_scalar::<_, String>(
            "WITH RECURSIVE chain(id) AS (
                SELECT ? UNION SELECT json_extract(e.payload, '$.recording_id')
                FROM cached_entities e JOIN chain ON e.entity_id = chain.id WHERE e.kind = 'recording_redirect'
             )
             SELECT e.payload FROM chain JOIN cached_entities e ON e.entity_id = chain.id WHERE e.kind = 'recording'",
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
        .take(PAGE_SIZE as usize + 1)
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

    fn next<T>(&self, rows: &mut Vec<T>) -> Option<String> {
        let more = rows.len() > PAGE_SIZE as usize;
        rows.truncate(PAGE_SIZE as usize);
        more.then(|| format!("{PREFIX}{}:{}", self.tag, self.offset + PAGE_SIZE))
    }
}

fn decode<T: DeserializeOwned>(payload: String) -> Result<T, AuthError> {
    serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable)
}

pub(super) fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::auth::{offline::tests::signed_grant, OfflineAccess, Role, Status, User};
    use zeroize::Zeroizing;

    #[test]
    fn cached_pages_preserve_positions_and_require_a_verified_profile() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let state = AuthClient::new(directory.path().to_owned()).unwrap();
            let mut session = Session {
                origin: "https://music.example/".parse().unwrap(),
                device: Uuid::new_v4(),
                access: Zeroizing::new(String::new()),
                refresh: Zeroizing::new(String::new()),
                pending_refresh: None,
                user: User {
                    id: Uuid::new_v4(),
                    username: "test".into(),
                    role: Role::User,
                    status: Status::Active,
                    version: 1,
                },
                offline: None,
            };
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let grant = signed_grant(session.user.id, session.device, now, now + 60, 1);
            session.offline =
                OfflineAccess::from_reply(None, Some(grant), session.user.id, session.device);
            let path = profile_path(&state.data_root, &session.origin, session.user.id);
            let mut database = open_database(&path).await.unwrap();
            let (playlist, original, canonical) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
            sqlx::query("INSERT INTO cached_entities VALUES
                ('playlist', ?1, 2, json_object('id', ?1, 'title', 'Mine', 'revision', 2, 'item_count', 13)),
                ('recording_redirect', ?2, 1, json_object('recording_id', ?3)),
                ('recording', ?3, 1, json_object('id', ?3, 'title', 'Track', 'artists', json_array(), 'version_kind', 'original'))")
                .bind(playlist.to_string()).bind(original.to_string()).bind(canonical.to_string())
                .execute(&mut database).await.unwrap();
            sqlx::query("WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i < 12)
                         INSERT INTO cached_entities
                         SELECT 'playlist_item', name, 2,
                           json_object('id', name, 'playlist_id', ?, 'recording_id', ?, 'position', i)
                         FROM (SELECT i, printf('00000000-0000-4000-8000-%012x', i) AS name FROM n)")
                .bind(playlist.to_string()).bind(original.to_string()).execute(&mut database).await.unwrap();
            sqlx::query(
                "INSERT INTO sync_state (scope, cursor, written_at) VALUES ('library', 'first', 0)",
            )
            .execute(&mut database)
            .await
            .unwrap();
            assert_eq!(
                list(&state, &session, None).await.unwrap().items[0].id,
                playlist
            );
            let first = items(&state, &session, playlist, None, None).await.unwrap();
            assert_eq!(first.page.items.len(), 10);
            assert_eq!(first.page.items[0].position, 0);
            assert!(first.page.items[0].recording.is_some());
            let cursor = first.page.next_cursor.as_deref();
            let last = items(&state, &session, playlist, Some(2), cursor)
                .await
                .unwrap();
            assert_eq!(last.page.items[0].position, 10);
            assert!(last.page.next_cursor.is_none());
            assert_eq!(
                list(&state, &session, cursor).await.err(),
                Some(AuthError::SyncConflict)
            );
            sqlx::query("UPDATE sync_state SET cursor = 'second'")
                .execute(&mut database)
                .await
                .unwrap();
            assert_eq!(
                items(&state, &session, playlist, Some(2), cursor)
                    .await
                    .err(),
                Some(AuthError::SyncConflict)
            );
            let item = first.page.items[0].id;
            let operation = Uuid::new_v4();
            sqlx::query(
                "CREATE TRIGGER reject_outbox BEFORE INSERT ON outbox
                         BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
            )
            .execute(&mut database)
            .await
            .unwrap();
            assert_eq!(
                super::super::outbox::remove(&state, &session, playlist, operation, item, 2)
                    .await
                    .err(),
                Some(AuthError::SyncStorageUnavailable)
            );
            assert_eq!(
                items(&state, &session, playlist, None, None)
                    .await
                    .unwrap()
                    .page
                    .items[0]
                    .id,
                item
            );
            sqlx::query("DROP TRIGGER reject_outbox")
                .execute(&mut database)
                .await
                .unwrap();
            for _ in 0..2 {
                let updated =
                    super::super::outbox::remove(&state, &session, playlist, operation, item, 2)
                        .await
                        .unwrap();
                assert_eq!(
                    (
                        updated.item_count,
                        updated.pending_removals,
                        updated.revision
                    ),
                    (12, 1, 2)
                );
            }
            assert_eq!(
                super::super::outbox::remove(
                    &state,
                    &session,
                    playlist,
                    operation,
                    first.page.items[1].id,
                    2
                )
                .await
                .err(),
                Some(AuthError::SyncConflict)
            );
            drop(database);
            let state = AuthClient::new(directory.path().to_owned()).unwrap();
            let reopened = pending_items(&state, &session, playlist, None)
                .await
                .unwrap()
                .unwrap();
            assert!(reopened.page.items.iter().all(|row| row.id != item));
            assert!(reopened
                .page
                .items
                .iter()
                .all(|row| row.recording.is_some()));
            let mut database = open_database(&path).await.unwrap();
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(count, 1);
            let unchanged: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM cached_entities WHERE kind = 'playlist_item'",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(unchanged, 13);

            let inserted = Uuid::new_v4();
            let insertion = Uuid::new_v4();
            let input = || super::super::PlaylistInsert {
                action: super::super::InsertAction::Insert,
                item_id: inserted,
                recording_id: canonical,
                base_version: 2,
            };
            for _ in 0..2 {
                let updated =
                    super::super::outbox::insert(&state, &session, playlist, insertion, input())
                        .await
                        .unwrap();
                assert_eq!((updated.item_count, updated.pending_insertions), (13, 1));
            }
            assert_eq!(
                items(
                    &state,
                    &session,
                    playlist,
                    Some(2),
                    reopened.page.next_cursor.as_deref()
                )
                .await
                .err(),
                Some(AuthError::SyncConflict)
            );
            let state = AuthClient::new(directory.path().to_owned()).unwrap();
            let first_with_insert = pending_items(&state, &session, playlist, Some(2))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(first_with_insert.page.items[0].id, inserted);
            assert!(first_with_insert.page.items[0].pending_insertion);

            sqlx::query("UPDATE outbox SET state = 'conflict' WHERE op_id = ?")
                .bind(operation.to_string())
                .execute(&mut database)
                .await
                .unwrap();
            let later_item = first.page.items[1].id;
            super::super::outbox::remove(&state, &session, playlist, Uuid::new_v4(), later_item, 2)
                .await
                .unwrap();
            let before_discard = items(&state, &session, playlist, None, None).await.unwrap();
            let cursor = before_discard.page.next_cursor.as_deref().unwrap();
            assert!(items(&state, &session, playlist, Some(2), Some(cursor))
                .await
                .is_ok());
            sqlx::query("DELETE FROM outbox WHERE op_id = ? AND state = 'conflict'")
                .bind(operation.to_string())
                .execute(&mut database)
                .await
                .unwrap();
            assert_eq!(
                items(&state, &session, playlist, Some(2), Some(cursor))
                    .await
                    .err(),
                Some(AuthError::SyncConflict)
            );
            let reloaded = items(&state, &session, playlist, None, None).await.unwrap();
            let last = items(
                &state,
                &session,
                playlist,
                Some(2),
                reloaded.page.next_cursor.as_deref(),
            )
            .await
            .unwrap();
            assert_eq!(
                reloaded
                    .page
                    .items
                    .iter()
                    .chain(&last.page.items)
                    .map(|row| row.position)
                    .collect::<Vec<_>>(),
                (0..13).collect::<Vec<_>>()
            );

            let moved = reloaded.page.items[3].id;
            let anchor = reloaded.page.items[1].id;
            let move_id = Uuid::new_v4();
            assert_eq!(
                super::super::outbox::move_item(
                    &state,
                    &session,
                    playlist,
                    move_id,
                    moved,
                    Some(later_item),
                    2
                )
                .await
                .err(),
                Some(AuthError::SyncConflict)
            );
            for _ in 0..2 {
                super::super::outbox::move_item(
                    &state,
                    &session,
                    playlist,
                    move_id,
                    moved,
                    Some(anchor),
                    2,
                )
                .await
                .unwrap();
            }
            assert_eq!(
                items(
                    &state,
                    &session,
                    playlist,
                    Some(2),
                    reloaded.page.next_cursor.as_deref()
                )
                .await
                .err(),
                Some(AuthError::SyncConflict)
            );
            super::super::outbox::remove(&state, &session, playlist, Uuid::new_v4(), anchor, 2)
                .await
                .unwrap();
            let state = AuthClient::new(directory.path().to_owned()).unwrap();
            let reordered = pending_items(&state, &session, playlist, Some(2))
                .await
                .unwrap()
                .unwrap();
            assert!(reordered.pending_moves);
            assert_eq!(
                [reordered.page.items[0].id, reordered.page.items[1].id],
                [inserted, moved]
            );
            let moves: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM outbox WHERE json_extract(payload, '$.action') = 'move'",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(moves, 1);

            let offline = session.offline.take();
            assert!(list(&state, &session, None).await.is_err());
            session.offline = offline;
            session.user.id = Uuid::new_v4();
            assert!(list(&state, &session, None).await.is_err());
            assert!(!can_fallback::<()>(&Err(AuthError::AuthForbidden)));
            assert!(!can_fallback::<()>(&Err(AuthError::AuthSessionExpired)));
        });
    }
}
