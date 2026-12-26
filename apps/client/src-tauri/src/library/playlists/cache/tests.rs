use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::auth::{offline::tests::signed_grant, OfflineAccess, Role, Status, User};
use zeroize::Zeroizing;

#[test]
fn cached_pages_preserve_positions_and_require_a_verified_profile() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        let mut session = Session::fixture(
            "https://music.example/".parse().unwrap(),
            Uuid::new_v4(),
            Zeroizing::new(String::new()),
            Zeroizing::new(String::new()),
            User {
                id: Uuid::new_v4(),
                username: "test".into(),
                role: Role::User,
                status: Status::Active,
                version: 1,
            },
            None,
        );
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let grant = signed_grant(session.user.id, session.device, now, now + 60, 1);
        session.replace_test_offline(OfflineAccess::from_reply(
            None,
            Some(grant),
            session.user.id,
            session.device,
        ));
        let path = profile_path(&state.data_root, &session.origin, session.user.id).unwrap();
        let mut database = open_database(&path).await.unwrap();
        let (playlist, original, canonical) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        sqlx::query("INSERT INTO cached_entities VALUES
            ('playlist', ?1, 2, json_object('id', ?1, 'title', 'Mine', 'revision', 2, 'item_count', 23)),
            ('recording_redirect', ?2, 1, json_object('recording_id', ?3)),
            ('recording', ?3, 1, json_object('id', ?3, 'title', 'Track', 'artists', json_array(), 'version_kind', 'original'))")
            .bind(playlist.to_string()).bind(original.to_string()).bind(canonical.to_string())
            .execute(&mut database).await.unwrap();
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i < 22)
                     INSERT INTO cached_entities
                     SELECT 'playlist_item', name, 2,
                       json_object('id', name, 'playlist_id', ?, 'recording_id', ?, 'position', i)
                     FROM (SELECT i, printf('00000000-0000-4000-8000-%012x', i) AS name FROM n)",
        )
        .bind(playlist.to_string())
        .bind(original.to_string())
        .execute(&mut database)
        .await
        .unwrap();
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
        assert_eq!(first.page.items.len(), 20);
        assert_eq!(first.page.items[0].position, 0);
        assert!(first.page.items[0].recording.is_some());
        let cursor = first.page.next_cursor.as_deref();
        let last = items(&state, &session, playlist, Some(2), cursor)
            .await
            .unwrap();
        assert_eq!(last.page.items[0].position, 20);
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
                (22, 1, 2)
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
        let unchanged: i64 =
            sqlx::query_scalar("SELECT count(*) FROM cached_entities WHERE kind = 'playlist_item'")
                .fetch_one(&mut database)
                .await
                .unwrap();
        assert_eq!(unchanged, 23);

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
            assert_eq!((updated.item_count, updated.pending_insertions), (23, 1));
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
            (0..23).collect::<Vec<_>>()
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

        let offline = session.replace_test_offline(None);
        assert!(list(&state, &session, None).await.is_err());
        session.replace_test_offline(offline);
        session.user.id = Uuid::new_v4();
        assert!(list(&state, &session, None).await.is_err());
        assert!(!can_fallback::<()>(&Err(AuthError::AuthForbidden)));
        assert!(!can_fallback::<()>(&Err(AuthError::AuthSessionExpired)));
    });
}
