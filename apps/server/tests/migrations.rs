use meowwave_server::{open_database, sqlite_options};
use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn taste_migration_seeds_revisions_from_existing_active_likes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(22, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users VALUES ('owner', 'Owner', 'owner', 'fixture', 'user', 'active', 1, 0, 0);
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES ('active','Track','track','original',0,1), ('inactive','Old','old','original',0,1);
         INSERT INTO likes VALUES ('owner','active',1,3,100), ('owner','inactive',0,2,100);",
    ).execute(&mut previous).await.unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let revision: i64 =
        sqlx::query_scalar("SELECT revision FROM taste_like_revisions WHERE user_id = 'owner'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(revision, 1);
    let active: Vec<(String, i64)> =
        sqlx::query_as("SELECT entity_id, version FROM likes WHERE active = 1")
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(active, [("active".to_owned(), 3)]);
}

#[tokio::test]
async fn history_migration_seeds_revisions_for_existing_attempts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(18, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users VALUES ('owner', 'Owner', 'owner', 'fixture', 'user', 'active', 1, 0, 0);
         INSERT INTO devices (id,user_id,name,platform,last_seen) VALUES ('device','owner','Test','windows',0);
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             VALUES ('track','Track','track','original',0,1);
         INSERT INTO playback_attempts
             (device_id,attempt_id,user_id,recording_id,first_seq,started_at,listened_ms,unique_ms,union_ranges,context)
             VALUES ('device','attempt','owner','track',1,10,0,0,'[]','{\"kind\":\"track\"}');",
    ).execute(&mut previous).await.unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let revision = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT revision FROM listening_history_revisions WHERE user_id = 'owner'",
        )
        .fetch_one(&database)
    };
    assert_eq!(revision().await.unwrap(), 1);
    sqlx::query("UPDATE playback_attempts SET listened_ms = 10")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(revision().await.unwrap(), 1);
    sqlx::query("DELETE FROM playback_attempts WHERE attempt_id = 'attempt'")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(revision().await.unwrap(), 2);
}

#[tokio::test]
async fn playback_attempt_migration_projects_existing_events_across_pages() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(17, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users VALUES ('owner', 'Owner', 'owner', 'fixture', 'user', 'active', 1, 0, 0);
         INSERT INTO devices (id,user_id,name,platform,last_seen) VALUES ('device','owner','Test','windows',0);
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             VALUES ('00000000-0000-4000-8000-000000000001','Track','track','original',0,1);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 251),
         events AS (
             SELECT i, printf('00000000-0000-4000-8000-%012x', i) AS event_id,
                    '00000000-0000-4000-8000-000000000002' AS attempt,
                    '00000000-0000-4000-8000-000000000001' AS recording
             FROM n
         )
         INSERT INTO listening_events
         SELECT 'device', event_id, 'owner', attempt, recording, i,
                (1767225600 + i) * 1000, (1767225600 + i) * 1000,
                json_object('event_id', event_id, 'attempt_id', attempt, 'recording_id', recording,
                    'seq', i, 'kind', CASE i WHEN 1 THEN 'start' WHEN 251 THEN 'finish' ELSE 'checkpoint' END,
                    'occurred_at', strftime('%Y-%m-%dT%H:%M:%SZ', 1767225600 + i, 'unixepoch'),
                    'played_ms', i * 1000, 'position_ms', i * 1000, 'duration_ms', 300000,
                    'ranges', json_array(json_object('start_ms', 0, 'end_ms', i * 1000)),
                    'speed', 1, 'context', json_object('kind', 'track'))
         FROM events;",
    ).execute(&mut previous).await.unwrap();
    sqlx::migrate!().run_to(18, &mut previous).await.unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_last_event BEFORE INSERT ON playback_attempts
                 WHEN NEW.listened_ms = 251000 BEGIN SELECT RAISE(ABORT, 'fixture'); END",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    assert!(open_database(&path).await.is_err());
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM listening_events), (SELECT count(*) FROM playback_attempts)",
    )
    .fetch_one(&mut previous)
    .await
    .unwrap();
    assert_eq!(counts, (251, 0));
    sqlx::query("DROP TRIGGER reject_last_event")
        .execute(&mut previous)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_last_interval BEFORE INSERT ON listening_intervals
         WHEN NEW.seq = 251 BEGIN SELECT RAISE(ABORT, 'fixture'); END",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    assert!(open_database(&path).await.is_err());
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    let daily_state: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM playback_attempts), (SELECT count(*) FROM listening_intervals),
                (SELECT count(*) FROM listening_daily)",
    ).fetch_one(&mut previous).await.unwrap();
    assert_eq!(daily_state, (1, 0, 0));
    sqlx::query("DROP TRIGGER reject_last_interval")
        .execute(&mut previous)
        .await
        .unwrap();
    previous.close().await.unwrap();

    for _ in 0..2 {
        let database = open_database(&path).await.unwrap();
        let attempts: Vec<(i64, i64, i64, String, bool)> = sqlx::query_as(
            "SELECT listened_ms, unique_ms, ended_at - started_at, terminal, full FROM playback_attempts",
        ).fetch_all(&database).await.unwrap();
        assert_eq!(
            attempts,
            [(251_000, 251_000, 250_000, "finish".to_owned(), true)]
        );
        let daily: Vec<(String, i64, i64, i64)> =
            sqlx::query_as("SELECT day, listened_ms, qualified, full FROM listening_daily")
                .fetch_all(&database)
                .await
                .unwrap();
        assert_eq!(daily, [("2026-01-01".to_owned(), 251_000, 1, 1)]);
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM listening_intervals")
            .fetch_one(&database)
            .await
            .unwrap();
        assert_eq!(count, 251);
        let revision: i64 = sqlx::query_scalar(
            "SELECT revision FROM listening_stats_revisions WHERE user_id = 'owner'",
        )
        .fetch_one(&database)
        .await
        .unwrap();
        assert_eq!(revision, 1);
        database.close().await;
    }
}

#[tokio::test]
async fn availability_scope_migration_preserves_like_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(15, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users VALUES ('owner', 'Owner', 'owner', 'fixture', 'user', 'active', 1, 0, 0);
         INSERT INTO devices (id,user_id,name,platform,last_seen) VALUES ('device','owner','Test','windows',0);
         INSERT INTO sync_snapshots (id,user_id,device_id,request_id,epoch,watermark,pull_cursor,expires_at,include_likes)
             SELECT 'snapshot','owner','device','request',epoch,0,'likes-cursor',1000,1 FROM sync_state;",
    ).execute(&mut previous).await.unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let mode: (bool, bool, String) = sqlx::query_as(
        "SELECT include_likes, include_availability, pull_cursor FROM sync_snapshots WHERE id = 'snapshot'",
    ).fetch_one(&database).await.unwrap();
    assert_eq!(mode, (true, false, "likes-cursor".to_owned()));
}

#[tokio::test]
async fn snapshot_scope_migration_preserves_existing_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(13, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users VALUES ('owner', 'Owner', 'owner', 'fixture', 'user', 'active', 1, 0, 0);
         INSERT INTO devices (id,user_id,name,platform,last_seen) VALUES ('device','owner','Test','windows',0);
         INSERT INTO sync_snapshots (id,user_id,device_id,request_id,epoch,watermark,pull_cursor,expires_at)
             SELECT 'snapshot','owner','device','request',epoch,0,'legacy-cursor',1000 FROM sync_state;
         INSERT INTO sync_snapshot_entries VALUES ('snapshot',1,'catalog','recording','track',1,'{}');",
    )
    .execute(&mut previous).await.unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let snapshot: (bool, String, String) = sqlx::query_as(
        "SELECT s.include_likes, s.pull_cursor, e.entity_id FROM sync_snapshots s
         JOIN sync_snapshot_entries e ON e.snapshot_id = s.id WHERE s.id = 'snapshot'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(
        snapshot,
        (false, "legacy-cursor".to_owned(), "track".to_owned())
    );
}

#[tokio::test]
async fn sync_state_migration_preserves_existing_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(9, &mut previous).await.unwrap();
    sqlx::query(
        "INSERT INTO change_log (seq, scope, kind, entity_key, version, operation, created_at)
                 VALUES (42, 'catalog', 'recording', 'existing', 2, 'delete', 0)",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let (epoch, retained_through): (String, i64) =
        sqlx::query_as("SELECT epoch, retained_through FROM sync_state WHERE singleton = 1")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(epoch.len(), 32);
    assert_eq!(retained_through, 0);
    let change: (i64, String, i64) =
        sqlx::query_as("SELECT seq, entity_key, version FROM change_log")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(change, (42, "existing".to_owned(), 2));
}

#[tokio::test]
async fn search_migration_indexes_preexisting_metadata_and_aliases() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(6, &mut previous).await.unwrap();
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES ('recording', 'Лунная волна', 'лунная волна', 'studio', 0, 1)",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO names (id, kind, entity_id, value, search_key, name_kind, origin)
                 VALUES ('alias', 'recording', 'recording', 'Moon', 'moon', 'alias', 'manual')",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let matches: Vec<String> = sqlx::query_scalar(
        "SELECT d.entity_id FROM catalog_search_index
         JOIN catalog_search_documents d ON d.row_id = catalog_search_index.rowid
         WHERE catalog_search_index MATCH 'лунная AND moon'",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(matches, ["recording"]);
}

#[tokio::test]
async fn catalog_migration_rolls_back_on_conflict_and_preserves_existing_accounts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(4, &mut previous).await.unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 VALUES ('owner', 'Owner', 'owner', 'test-hash', 'admin', 'active', 1, 0, 0)")
        .execute(&mut previous).await.unwrap();
    sqlx::query("CREATE TABLE recording_credits (legacy_column TEXT)")
        .execute(&mut previous)
        .await
        .unwrap();
    previous.close().await.unwrap();

    assert!(open_database(&path).await.is_err());
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    let partial: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_schema WHERE name IN ('works', 'artists', 'recordings')",
    )
    .fetch_one(&mut previous)
    .await
    .unwrap();
    assert_eq!(partial, 0);
    sqlx::query("DROP TABLE recording_credits")
        .execute(&mut previous)
        .await
        .unwrap();
    previous.close().await.unwrap();

    for _ in 0..2 {
        let current = open_database(&path).await.unwrap();
        let user: String = sqlx::query_scalar("SELECT username FROM users WHERE id = 'owner'")
            .fetch_one(&current)
            .await
            .unwrap();
        assert_eq!(user, "Owner");
        let tracks: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
            .fetch_one(&current)
            .await
            .unwrap();
        assert_eq!(tracks, 0);
        assert!(sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&current)
            .await
            .unwrap()
            .is_empty());
        current.close().await;
    }
}

#[tokio::test]
async fn upgrades_prototype_database_and_reopens_without_losing_data() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let prototype = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    prototype.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    sqlx::query(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         VALUES ('user-1', 'Alice', 'alice', 'test-hash', 'admin', 'active', 1, 0, 0),
                ('user-2', 'Bob', 'bob', 'test-hash', 'user', 'active', 1, 0, 0)",
    )
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO devices (id, user_id, name, platform, last_seen)
         VALUES ('device-1', 'user-1', 'Laptop', 'windows', 0)",
    )
    .execute(&database)
    .await
    .unwrap();
    database.close().await;

    let database = open_database(&path).await.unwrap();
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(users, 2);

    let error = sqlx::query(
        "INSERT INTO sessions (id, user_id, device_id, access_hash, refresh_hash, expires_at, access_expires_at)
         VALUES ('session-1', 'user-2', 'device-1', x'01', x'02', 2, 1)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(error
        .as_database_error()
        .unwrap()
        .is_foreign_key_violation());
    database.close().await;
}

#[tokio::test]
async fn failed_migration_does_not_leave_partially_applied_accounts_schema() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("incompatible.sqlite");
    let mut legacy = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::query("CREATE TABLE devices (unrelated_column TEXT)")
        .execute(&mut legacy)
        .await
        .unwrap();
    legacy.close().await.unwrap();

    assert!(open_database(&path).await.is_err());

    let mut legacy = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    let users_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'users')")
            .fetch_one(&mut legacy)
            .await
            .unwrap();
    assert!(!users_exists);
    sqlx::query("SELECT unrelated_column FROM devices")
        .fetch_optional(&mut legacy)
        .await
        .unwrap();
    legacy.close().await.unwrap();
}

#[tokio::test]
async fn embedding_registry_migration_enforces_versioned_vector_cache() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(37, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES ('track','Track','track','original',0,1);",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO embedding_models
            (id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
         VALUES
            ('model-1','fixture/model','v1',4,'{\"sample_rate\":48000}',
             '0000000000000000000000000000000000000000000000000000000000000001',
             'allowed','test-license',0,0),
            ('model-2','fixture/model','v2',4,'{\"sample_rate\":48000}',
             '0000000000000000000000000000000000000000000000000000000000000002',
             'candidate','test-license',0,0);",
    )
    .execute(&database)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES
            ('track','model-1','v1',4,x'0000803f0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000003',
             'worker:analysis-1',0);",
    )
    .execute(&database)
    .await
    .unwrap();

    let duplicate = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-1','v1',4,x'0000803f0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000004',
             'worker:analysis-2',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(duplicate
        .to_string()
        .contains("UNIQUE constraint failed: embeddings.recording_id"));

    let oversized_model = sqlx::query(
        "INSERT INTO embedding_models
            (id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
         VALUES ('model-big','fixture/big','v1',2049,'{}',
             '0000000000000000000000000000000000000000000000000000000000000005',
             'candidate','test-license',0,0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(oversized_model
        .as_database_error()
        .unwrap()
        .to_string()
        .contains("CHECK constraint failed"));

    let oversized_vector = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-2','v2',2049,?,
             '0000000000000000000000000000000000000000000000000000000000000006',
             'worker:analysis-3',0)",
    )
    .bind(vec![0_u8; 2049 * 4])
    .execute(&database)
    .await
    .unwrap_err();
    assert!(oversized_vector
        .as_database_error()
        .unwrap()
        .to_string()
        .contains("CHECK constraint failed"));

    let short_vector = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-2','v2',4,x'0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000007',
             'worker:analysis-4',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(short_vector
        .as_database_error()
        .unwrap()
        .to_string()
        .contains("CHECK constraint failed"));

    let empty_provenance = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-2','v2',4,x'0000803f0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000008','','0')",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(empty_provenance
        .as_database_error()
        .unwrap()
        .to_string()
        .contains("CHECK constraint failed"));

    let wrong_version = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-1','v9',4,x'0000803f0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000009',
             'worker:analysis-5',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(wrong_version
        .as_database_error()
        .unwrap()
        .is_foreign_key_violation());

    let unknown_model = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-absent','v1',4,x'0000803f0000803f0000803f0000803f',
             '000000000000000000000000000000000000000000000000000000000000000a',
             'worker:analysis-6',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(unknown_model
        .as_database_error()
        .unwrap()
        .is_foreign_key_violation());

    let unknown_recording = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track-absent','model-1','v1',4,x'0000803f0000803f0000803f0000803f',
             '000000000000000000000000000000000000000000000000000000000000000b',
             'worker:analysis-7',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(unknown_recording
        .as_database_error()
        .unwrap()
        .is_foreign_key_violation());

    // Граница 2048 допустима: модель и вектор из 2048 float32 (8192 байта).
    sqlx::query(
        "INSERT INTO embedding_models
            (id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
         VALUES ('model-edge','fixture/edge','v1',2048,'{}',
             '000000000000000000000000000000000000000000000000000000000000000c',
             'candidate','test-license',0,0)",
    )
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-edge','v1',2048,?,
             '000000000000000000000000000000000000000000000000000000000000000d',
             'worker:analysis-8',0)",
    )
    .bind(vec![0_u8; 2048 * 4])
    .execute(&database)
    .await
    .unwrap();
    database.close().await;

    for _ in 0..2 {
        let current = open_database(&path).await.unwrap();
        let vectors: i64 = sqlx::query_scalar("SELECT count(*) FROM embeddings")
            .fetch_one(&current)
            .await
            .unwrap();
        assert_eq!(vectors, 2);
        let models: i64 = sqlx::query_scalar("SELECT count(*) FROM embedding_models")
            .fetch_one(&current)
            .await
            .unwrap();
        assert_eq!(models, 3);
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&current)
                .await
                .unwrap()
                .is_empty()
        );
        current.close().await;
    }
}
