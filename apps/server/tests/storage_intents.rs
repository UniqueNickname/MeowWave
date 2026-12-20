use meowwave_server::sqlite_options;
use sqlx::{Connection, SqliteConnection};
use std::path::Path;

// These tests protect the behavior of the historical migrations.
async fn open_legacy_database(path: &Path) -> SqliteConnection {
    let mut database = SqliteConnection::connect_with(&sqlite_options(path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(119, &mut database).await.unwrap();
    database
}

#[tokio::test]
async fn legacy_storage_intents_are_durable_shared_and_not_created_by_catalog_publication() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(51, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         VALUES ('a', 'A', 'a', 'test-hash', 'admin', 'active', 1, 0, 0),
                ('b', 'B', 'b', 'test-hash', 'user', 'active', 1, 0, 0);
         INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('liked', 'Liked', 'liked', 'studio', 0, 1),
                ('album-track', 'Album track', 'album track', 'studio', 0, 1),
                ('untouched', 'Untouched', 'untouched', 'studio', 0, 1);
         INSERT INTO recording_sources VALUES ('source', 'untouched', 'youtube', 'abcdefghijk');
         INSERT INTO likes VALUES ('a', 'liked', 1, 1, 10);
         INSERT INTO release_groups (id, title, sort_key, type, date_precision, created_at)
         VALUES ('group', 'Album', 'album', 'album', 'unknown', 0);
         INSERT INTO releases (id, group_id, title, date_precision, revision)
         VALUES ('release', 'group', 'Album', 'unknown', 1);
         INSERT INTO release_tracks VALUES ('release', 1, 1, 'album-track');",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();
    let mut database = open_legacy_database(&path).await;
    let initial: Vec<String> =
        sqlx::query_scalar("SELECT recording_id FROM storage_recording_intents")
            .fetch_all(&mut database)
            .await
            .unwrap();
    assert_eq!(initial, ["liked"]);

    sqlx::raw_sql(
        "INSERT INTO likes VALUES ('b', 'liked', 1, 1, 20);
         UPDATE likes SET active = 0 WHERE entity_id = 'liked';
         INSERT INTO saved_albums VALUES ('a', 'group', 1, 1, 30);
         INSERT INTO saved_albums VALUES ('b', 'group', 1, 1, 40);",
    )
    .execute(&mut database)
    .await
    .unwrap();
    database.close().await.unwrap();

    let mut database = open_legacy_database(&path).await;
    let jobs: Vec<(String, String)> = sqlx::query_as(
        "SELECT coalesce(recording_id, release_id), kind FROM storage_jobs ORDER BY 1",
    )
    .fetch_all(&mut database)
    .await
    .unwrap();
    assert_eq!(
        jobs,
        [
            ("album-track".to_owned(), "resolve".to_owned()),
            ("liked".to_owned(), "resolve".to_owned()),
            ("release".to_owned(), "artwork".to_owned()),
        ]
    );
    let enabled: bool = sqlx::query_scalar("SELECT auto_fill_enabled FROM storage_policy")
        .fetch_one(&mut database)
        .await
        .unwrap();
    assert!(enabled);
}

#[tokio::test]
async fn playback_only_intents_are_removed_on_upgrade_and_not_recreated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(70, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         VALUES ('a', 'A', 'a', 'test-hash', 'admin', 'active', 1, 0, 0);
         INSERT INTO devices (id, user_id, name, platform, last_seen)
         VALUES ('device', 'a', 'Device', 'windows', 0);
         INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('played', 'Played', 'played', 'studio', 0, 1),
                ('liked', 'Liked', 'liked', 'studio', 0, 1),
                ('new', 'New', 'new', 'studio', 0, 1);
         INSERT INTO playback_attempts
             (device_id, attempt_id, user_id, recording_id, first_seq, started_at,
              listened_ms, unique_ms, union_ranges, context)
         VALUES ('device', 'attempt1', 'a', 'played', 1, 10, 1000, 1000, '[]', '{}'),
                ('device', 'attempt2', 'a', 'liked', 1, 20, 1000, 1000, '[]', '{}');
         INSERT INTO likes VALUES ('a', 'liked', 1, 1, 30);",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();
    let mut database = open_legacy_database(&path).await;
    sqlx::raw_sql(
        "UPDATE playback_attempts SET listened_ms = 2000 WHERE attempt_id = 'attempt1';
         INSERT INTO playback_attempts
             (device_id, attempt_id, user_id, recording_id, first_seq, started_at,
              listened_ms, unique_ms, union_ranges, context)
         VALUES ('device', 'attempt3', 'a', 'new', 1, 40, 1000, 1000, '[]', '{}');",
    )
    .execute(&mut database)
    .await
    .unwrap();
    let intents: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM storage_recording_intents ORDER BY recording_id",
    )
    .fetch_all(&mut database)
    .await
    .unwrap();
    assert_eq!(intents, ["liked"]);
    let status: String =
        sqlx::query_scalar("SELECT status FROM storage_jobs WHERE recording_id = 'played'")
            .fetch_one(&mut database)
            .await
            .unwrap();
    assert_eq!(status, "cancelled");
    sqlx::query("INSERT INTO likes VALUES ('a', 'played', 1, 1, 50)")
        .execute(&mut database)
        .await
        .unwrap();
    let queued: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_jobs WHERE recording_id = 'played' AND status = 'queued'",
    )
    .fetch_one(&mut database)
    .await
    .unwrap();
    assert_eq!(queued, 1);
}
