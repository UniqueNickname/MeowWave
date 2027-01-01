use super::*;

#[test]
fn reviews_playlist_deletion_against_the_current_cached_revision() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let mut database =
            crate::library::profile_db::fixture::create(&directory.path().join("sync.sqlite"))
                .await;
        let [playlist, removed, operation, discard] = std::array::from_fn(|_| Uuid::new_v4());
        for (id, key) in [(playlist, operation), (removed, discard)] {
            sqlx::query(
                "INSERT INTO outbox (kind,entity_id,op_id,base_version,payload,state)
                             VALUES ('playlist_delete',?,?,2,'{}','conflict')",
            )
            .bind(id.to_string())
            .bind(key.to_string())
            .execute(&mut database)
            .await
            .unwrap();
        }
        sqlx::query("INSERT INTO cached_entities VALUES ('playlist', ?, 5, ?)")
            .bind(playlist.to_string())
            .bind(
                json!({"id":playlist,"title":"Updated mix","revision":5,"item_count":0})
                    .to_string(),
            )
            .execute(&mut database)
            .await
            .unwrap();

        let conflicts = read_conflicts(&mut database).await.unwrap();
        assert_eq!(conflicts.len(), 2);
        assert_eq!(conflicts[0].action, "delete");
        assert_eq!(conflicts[0].item_id, None);
        assert_eq!(conflicts[0].playlist_title.as_deref(), Some("Updated mix"));
        assert_eq!(conflicts[0].current_revision, Some(5));
        assert_eq!(conflicts[1].current_revision, None);
        assert_eq!(
            resolve(&mut database, discard, Some(5)).await,
            Err(AuthError::SyncConflict)
        );
        assert_eq!(
            resolve(&mut database, operation, Some(4)).await,
            Err(AuthError::SyncConflict)
        );
        resolve(&mut database, discard, None).await.unwrap();
        resolve(&mut database, operation, Some(5)).await.unwrap();
        assert!(read_conflicts(&mut database).await.unwrap().is_empty());
        let retry: PendingEdit = sqlx::query_as(
            "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE state = 'pending'",
        )
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(retry.local_seq, 1);
        assert_ne!(retry.op_id, operation.to_string());
        assert_eq!(retry.base_version, 5);
        assert_eq!(retry.id, playlist.to_string());
        assert_eq!(retry.request().unwrap()["payload"], json!({}));
        assert_eq!(
            resolve(&mut database, operation, None).await,
            Err(AuthError::SyncConflict)
        );
        let visible: i64 = sqlx::query_scalar("SELECT count(*) FROM playlist_cards")
            .fetch_one(&mut database)
            .await
            .unwrap();
        assert_eq!(visible, 0);
    });
}

#[test]
fn conflict_confirmation_checks_the_reviewed_revision_and_replaces_the_key() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut database = crate::library::profile_db::fixture::create(&path).await;
        let (playlist, item, operation) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        sqlx::query(
            "INSERT INTO cached_entities VALUES
                         ('playlist', ?1, 3, json_object('title', 'Mine')),
                         ('playlist_item', ?2, 3, json_object('playlist_id', ?1))",
        )
        .bind(playlist.to_string())
        .bind(item.to_string())
        .execute(&mut database)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload, state)
                         VALUES (?, 'playlist_item', ?, 1, ?, 'conflict')",
        )
        .bind(operation.to_string())
        .bind(playlist.to_string())
        .bind(json!({"action":"remove","item_id":item}).to_string())
        .execute(&mut database)
        .await
        .unwrap();
        drop(database);
        let mut database = crate::library::profile_db::open_database(&path)
            .await
            .unwrap();
        let review = read_conflicts(&mut database).await.unwrap();
        assert_eq!(review[0].current_revision, Some(3));
        assert_eq!(
            resolve(&mut database, operation, Some(2)).await,
            Err(AuthError::SyncConflict)
        );
        resolve(&mut database, operation, Some(3)).await.unwrap();
        let (new_key, revision, state): (String, i64, String) =
            sqlx::query_as("SELECT op_id, base_version, state FROM outbox")
                .fetch_one(&mut database)
                .await
                .unwrap();
        assert_ne!(new_key, operation.to_string());
        assert_eq!((revision, state.as_str()), (3, "pending"));
        assert!(read_conflicts(&mut database).await.unwrap().is_empty());
        assert_eq!(
            resolve(&mut database, operation, None).await,
            Err(AuthError::SyncConflict)
        );
        sqlx::query("UPDATE outbox SET state = 'conflict'")
            .execute(&mut database)
            .await
            .unwrap();
        sqlx::query("DELETE FROM cached_entities WHERE kind = 'playlist_item'")
            .execute(&mut database)
            .await
            .unwrap();
        let key = Uuid::parse_str(&new_key).unwrap();
        assert!(read_conflicts(&mut database).await.unwrap()[0]
            .current_revision
            .is_none());
        assert_eq!(
            resolve(&mut database, key, Some(3)).await,
            Err(AuthError::SyncConflict)
        );
        resolve(&mut database, key, None).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
            .fetch_one(&mut database)
            .await
            .unwrap();
        assert_eq!(count, 0);
    });
}
