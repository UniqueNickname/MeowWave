use super::*;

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
