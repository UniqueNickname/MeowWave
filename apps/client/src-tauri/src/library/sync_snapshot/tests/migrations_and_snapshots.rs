use super::*;
use crate::library::profile_db::migrations;
use sqlx::sqlite::SqliteConnectOptions;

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
        migrations().run_to(10, &mut previous).await.unwrap();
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
        migrations().run_to(6, &mut previous).await.unwrap();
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
fn download_registry_reset_keeps_files_links_and_pending_likes() {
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
        migrations().run_to(20, &mut previous).await.unwrap();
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
            let saved: (String, i64, i64, i64) = sqlx::query_as(
                "SELECT op_id, (SELECT count(*) FROM local_audio_links),
                        (SELECT count(*) FROM cached_entities),
                        (SELECT count(*) FROM managed_audio)
                 FROM outbox WHERE op_id = 'pending'",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(saved, ("pending".into(), 1, 1, 0));
            assert!(sqlx::query(
                "INSERT INTO managed_audio
                 (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at)
                 VALUES ('new','new-asset','New',1,zeroblob(32),1000,0)",
            )
            .execute(&mut database)
            .await
            .is_err());
            database.close().await.unwrap();
            assert_eq!(std::fs::read(&audio).unwrap(), b"fixture bytes");
        }
    });
}

#[test]
fn size_limit_migration_preserves_audio_and_dependent_state() {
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
        migrations().run_to(47, &mut previous).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO managed_audio VALUES
                 ('old','asset','Old',41943040,zeroblob(32),1000,0,'flac','Artist/Album/Old.flac');
             INSERT INTO managed_retention VALUES ('old','revision',1,2,3);
             INSERT INTO local_embedding_analysis VALUES ('device','old','asset','model',1,0);",
        )
        .execute(&mut previous)
        .await
        .unwrap();
        previous.close().await.unwrap();

        let mut database = open_database(&path).await.unwrap();
        let unknown: Option<String> =
            sqlx::query_scalar("SELECT provenance FROM managed_audio WHERE recording_id='old'")
                .fetch_one(&mut database)
                .await
                .unwrap();
        assert!(unknown.is_none());
        let original: (String, i64, String, String, i64, i64) = sqlx::query_as(
            "SELECT asset_id,size_bytes,extension,relative_path,
                (SELECT count(*) FROM managed_retention),
                (SELECT complete FROM local_embedding_analysis)
             FROM managed_audio WHERE recording_id='old'",
        )
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(
            original,
            (
                "asset".into(),
                41943040,
                "flac".into(),
                "Artist/Album/Old.flac".into(),
                1,
                1
            )
        );
        sqlx::query(
            "INSERT INTO managed_audio (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,extension,relative_path) VALUES
                ('large','large-asset','Large',104857600,zeroblob(32),1000,0,'flac','Artist/Album/Large.flac')",
        )
        .execute(&mut database)
        .await
        .unwrap();
        assert!(
            sqlx::query("UPDATE managed_audio SET size_bytes=0 WHERE recording_id='large'")
                .execute(&mut database)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("UPDATE managed_audio SET relative_path='artist/album/old.flac' WHERE recording_id='large'")
                .execute(&mut database)
                .await
                .is_err()
        );
        sqlx::query("DELETE FROM managed_audio WHERE recording_id='old'")
            .execute(&mut database)
            .await
            .unwrap();
        let count: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM managed_retention)
                  + (SELECT count(*) FROM local_embedding_analysis)",
        )
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(count, 0);
    });
}

#[test]
fn concurrent_profile_opens_apply_pending_migrations_once() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let upgraded = directory.path().join("existing.sqlite");
        let mut previous = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&upgraded)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        migrations().run_to(47, &mut previous).await.unwrap();
        sqlx::query(
            "INSERT INTO managed_audio VALUES
             ('old','asset','Old',41943040,zeroblob(32),1000,0,'flac','Artist/Album/Old.flac')",
        )
        .execute(&mut previous)
        .await
        .unwrap();
        previous.close().await.unwrap();

        for (path, expected_audio) in [
            (upgraded, 1_i64),
            (directory.path().join("fresh.sqlite"), 0),
        ] {
            let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(8));
            let mut tasks = Vec::new();
            for _ in 0..8 {
                let barrier = barrier.clone();
                let path = path.clone();
                tasks.push(tauri::async_runtime::spawn(async move {
                    barrier.wait().await;
                    let mut database = open_database(&path).await.unwrap();
                    let applied: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM _sqlx_migrations WHERE version=48 AND success=1",
                    )
                    .fetch_one(&mut database)
                    .await
                    .unwrap();
                    let audio: i64 = sqlx::query_scalar("SELECT count(*) FROM managed_audio")
                        .fetch_one(&mut database)
                        .await
                        .unwrap();
                    assert_eq!((applied, audio), (1, expected_audio));
                    database.close().await.unwrap();
                }));
            }
            for task in tasks {
                task.await.unwrap();
            }
        }
    });
}

#[test]
fn legacy_audio_format_migration_preserves_existing_registry_and_metadata() {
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
        migrations().run_to(61, &mut previous).await.unwrap();
        sqlx::raw_sql(
            r#"INSERT INTO managed_audio
                 VALUES ('old','asset','Old',3,zeroblob(32),1000,0,'flac',
                         'Artist/Album/Old.flac','{"id":"old"}');
               INSERT INTO managed_retention VALUES ('old','revision',1,2,3);
               INSERT INTO local_embedding_analysis VALUES ('device','old','asset','model',1,0);"#,
        )
        .execute(&mut previous)
        .await
        .unwrap();
        previous.close().await.unwrap();

        let mut database = open_database(&path).await.unwrap();
        let original: (String, i64, i64) = sqlx::query_as(
            "SELECT catalog_payload,(SELECT count(*) FROM managed_retention),
                    (SELECT count(*) FROM local_embedding_analysis)
             FROM managed_audio WHERE recording_id='old'",
        )
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(original, (r#"{"id":"old"}"#.into(), 1, 1));
        for extension in ["aac", "ogg", "opus"] {
            sqlx::query(
                "INSERT INTO managed_audio
                 (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,extension,relative_path)
                 VALUES (?1,?1,'New',3,zeroblob(32),1000,0,?1,?2)",
            )
            .bind(extension)
            .bind(format!("Artist/Album/New.{extension}"))
            .execute(&mut database)
            .await
            .unwrap();
        }
        let violations = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&mut database)
            .await
            .unwrap();
        assert!(violations.is_empty());
    });
}
