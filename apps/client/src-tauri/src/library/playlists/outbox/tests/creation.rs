use super::*;

#[test]
fn creation_review_keeps_the_server_copy_and_replaces_only_the_conflicted_operation() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut database = crate::library::profile_db::fixture::create(&path).await;
        let [playlist, operation, unrelated, pending] = std::array::from_fn(|_| Uuid::new_v4());
        sqlx::query("INSERT INTO cached_entities VALUES ('playlist', ?, 5, ?)")
            .bind(playlist.to_string())
            .bind(
                json!({"id":playlist,"title":"Server mix","revision":5,"item_count":0}).to_string(),
            )
            .execute(&mut database)
            .await
            .unwrap();
        for (id, op, kind, state, title) in [
            (
                playlist,
                operation,
                "playlist_create",
                "conflict",
                "Draft mix",
            ),
            (Uuid::new_v4(), unrelated, "like", "conflict", "Unrelated"),
            (
                Uuid::new_v4(),
                pending,
                "playlist_create",
                "pending",
                "Pending mix",
            ),
        ] {
            sqlx::query("INSERT INTO outbox (kind,entity_id,op_id,base_version,payload,state) VALUES (?,?,?,0,?,?)")
                .bind(kind).bind(id.to_string()).bind(op.to_string()).bind(json!({"title":title}).to_string())
                .bind(state).execute(&mut database).await.unwrap();
        }
        let conflicts = read_creation_conflicts(&mut database).await.unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].op_id, operation.to_string());
        assert_eq!(conflicts[0].title, "Draft mix");
        assert_eq!(conflicts[0].server_title.as_deref(), Some("Server mix"));
        for id in [unrelated, pending] {
            assert_eq!(
                resolve_creation(&mut database, id, CreationResolution::Discard).await,
                Err(AuthError::SyncConflict)
            );
        }
        sqlx::query(
            "CREATE TRIGGER reject_retry BEFORE UPDATE ON outbox
                         BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
        )
        .execute(&mut database)
        .await
        .unwrap();
        assert_eq!(
            resolve_creation(&mut database, operation, CreationResolution::Retry).await,
            Err(AuthError::SyncStorageUnavailable)
        );
        assert_eq!(
            read_creation_conflicts(&mut database).await.unwrap()[0].op_id,
            operation.to_string()
        );
        sqlx::query("DROP TRIGGER reject_retry")
            .execute(&mut database)
            .await
            .unwrap();
        resolve_creation(&mut database, operation, CreationResolution::Retry)
            .await
            .unwrap();
        assert_eq!(
            resolve_creation(&mut database, operation, CreationResolution::Discard).await,
            Err(AuthError::SyncConflict)
        );
        database.close().await.unwrap();
        let mut database = crate::library::profile_db::open_database(&path)
            .await
            .unwrap();
        let retry: PendingEdit = sqlx::query_as(
            "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE kind = 'playlist_create' AND state = 'pending' AND local_seq = 1",
        )
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_ne!(retry.op_id, operation.to_string());
        assert_ne!(retry.id, playlist.to_string());
        assert_eq!(
            retry.request().unwrap()["payload"],
            json!({"title":"Draft mix"})
        );
        assert_eq!(retry.base_version, 0);
        sqlx::query("UPDATE outbox SET state = 'conflict' WHERE op_id = ?")
            .bind(&retry.op_id)
            .execute(&mut database)
            .await
            .unwrap();
        resolve_creation(
            &mut database,
            retry.op_id.parse().unwrap(),
            CreationResolution::Discard,
        )
        .await
        .unwrap();
        assert!(read_creation_conflicts(&mut database)
            .await
            .unwrap()
            .is_empty());
        let server: String = sqlx::query_scalar(
            "SELECT json_extract(payload, '$.title')
                FROM projected_playlists WHERE entity_id = ?",
        )
        .bind(playlist.to_string())
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(server, "Server mix");
        let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
            .fetch_one(&mut database)
            .await
            .unwrap();
        assert_eq!(remaining, 2);
    });
}
