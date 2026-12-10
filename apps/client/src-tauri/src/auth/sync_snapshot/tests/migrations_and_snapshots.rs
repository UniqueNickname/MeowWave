use super::*;

#[test]
fn availability_conflict_migration_recovers_only_a_known_different_version() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut previous = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        MIGRATIONS.run_to(10, &mut previous).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO cached_entities VALUES ('availability', 'device/reported', 3, '{}');
             INSERT INTO outbox (kind, entity_id, op_id, base_version, payload, state) VALUES
                ('availability', 'device/reported', 'stale', 1, '{}', 'conflict'),
                ('availability', 'device/unknown', 'unknown', 0, '{}', 'conflict'),
                ('like', 'recording', 'like', 1, '{}', 'conflict');",
        )
        .execute(&mut previous)
        .await
        .unwrap();
        previous.close().await.unwrap();
        let mut database = open_database(&path).await.unwrap();
        let saved: Vec<(String, Option<i64>)> =
            sqlx::query_as("SELECT op_id, conflict_revision FROM outbox ORDER BY local_seq")
                .fetch_all(&mut database)
                .await
                .unwrap();
        assert_eq!(
            saved,
            [
                ("stale".into(), Some(3)),
                ("unknown".into(), None),
                ("like".into(), None)
            ]
        );
    });
}

#[test]
fn legacy_checkpoint_migration_keeps_the_cached_library_and_outbox() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut previous = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        MIGRATIONS.run_to(6, &mut previous).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO sync_state VALUES ('library', 'legacy', 42);
             INSERT INTO cached_entities VALUES ('playlist', 'playlist', 2, '{}');
             INSERT INTO outbox (op_id,kind,entity_id,base_version,payload)
             VALUES ('operation','playlist_item','playlist',2,'{}');",
        )
        .execute(&mut previous)
        .await
        .unwrap();
        previous.close().await.unwrap();
        let mut database = open_database(&path).await.unwrap();
        let saved: (String, i64, bool, bool, i64, i64) = sqlx::query_as(
            "SELECT cursor, written_at, include_likes, include_availability, (SELECT count(*) FROM cached_entities),
                    (SELECT count(*) FROM outbox) FROM sync_state",
        )
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(saved, ("legacy".into(), 42, false, false, 1, 1));
    });
}

#[test]
fn snapshots_replace_the_cache_and_cursor_only_after_all_pages_succeed() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cache.sqlite");
        let mut cache = Cache::open(&path).await.unwrap();
        cache.stage(vec![row(1, "Old")]).await.unwrap();
        cache.publish("old-cursor").await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
             VALUES ('local operation', 'playlist_item', 'playlist', 1, '{}');",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        drop(cache);

        let mut download = Cache::open(&path).await.unwrap();
        download.stage(vec![row(1, "Partial")]).await.unwrap();
        let recording = Uuid::new_v4();
        let malformed_like: SnapshotRow = serde_json::from_value(json!({
            "seq":2,"scope":"personal","kind":"like","entity_id":recording,
            "version":1,"action":"upsert","payload":{"entity_id":recording,"active":false,
            "version":2,"changed_at":"2026-01-02T00:00:00Z"}
        }))
        .unwrap();
        assert_eq!(
            download.stage(vec![malformed_like]).await,
            Err(AuthError::UnexpectedResponse)
        );
        assert_eq!(
            download.stage(vec![row(3, "Missing page")]).await,
            Err(AuthError::UnexpectedResponse)
        );
        drop(download);
        let mut cache = Cache::open(&path).await.unwrap();
        assert_eq!(
            visible(&mut cache).await,
            ("Old".to_owned(), "old-cursor".to_owned())
        );

        cache.stage(vec![row(1, "New")]).await.unwrap();
        sqlx::query(
            "CREATE TRIGGER reject_cursor BEFORE UPDATE ON sync_state
                     BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(
            cache.publish("new-cursor").await,
            Err(AuthError::SyncStorageUnavailable)
        );
        assert_eq!(
            visible(&mut cache).await,
            ("Old".to_owned(), "old-cursor".to_owned())
        );
        sqlx::query("DROP TRIGGER reject_cursor")
            .execute(&mut cache.database)
            .await
            .unwrap();
        cache.publish("new-cursor").await.unwrap();
        drop(cache);

        let mut cache = Cache::open(&path).await.unwrap();
        assert_eq!(
            visible(&mut cache).await,
            ("New".to_owned(), "new-cursor".to_owned())
        );
        let pending: String = sqlx::query_scalar("SELECT op_id FROM outbox")
            .fetch_one(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(pending, "local operation");
    });
}

#[test]
fn managed_audio_upgrade_keeps_files_links_and_pending_likes() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let audio = directory.path().join("fixture.m4a");
        std::fs::write(&audio, b"fixture bytes").unwrap();
        let mut previous = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        MIGRATIONS.run_to(20, &mut previous).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO local_audio_links VALUES ('track', x'4100');
             INSERT INTO managed_audio VALUES ('track', 'asset', 'Track', 13, zeroblob(32), 1000, 0);
             INSERT INTO cached_entities VALUES ('like', 'track', 1, '{}');
             INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
             VALUES ('pending', 'like', 'track', 1, '{}');",
        )
        .execute(&mut previous)
        .await
        .unwrap();
        previous.close().await.unwrap();

        for _ in 0..2 {
            let mut database = open_database(&path).await.unwrap();
            let saved: (String, String, i64, i64) = sqlx::query_as(
                "SELECT asset_id, op_id, (SELECT count(*) FROM local_audio_links),
                        (SELECT count(*) FROM cached_entities)
                 FROM managed_audio JOIN outbox ON outbox.entity_id = managed_audio.recording_id
                 WHERE recording_id = 'track' AND op_id = 'pending'",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(saved, ("asset".into(), "pending".into(), 1, 1));
            let extension: String = sqlx::query_scalar("SELECT extension FROM managed_audio")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(extension, "m4a");
            let relative: Option<String> = sqlx::query_scalar("SELECT relative_path FROM managed_audio")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert!(relative.is_none());
            database.close().await.unwrap();
            assert_eq!(std::fs::read(&audio).unwrap(), b"fixture bytes");
        }
    });
}
