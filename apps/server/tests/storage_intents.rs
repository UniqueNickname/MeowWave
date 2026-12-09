use meowwave_server::{open_database, sqlite_options};
use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn storage_intents_are_durable_shared_and_not_created_by_catalog_publication() {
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
    let database = open_database(&path).await.unwrap();
    let initial: Vec<String> =
        sqlx::query_scalar("SELECT recording_id FROM storage_recording_intents")
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(initial, ["liked"]);

    sqlx::raw_sql(
        "INSERT INTO likes VALUES ('b', 'liked', 1, 1, 20);
         UPDATE likes SET active = 0 WHERE entity_id = 'liked';
         INSERT INTO saved_albums VALUES ('a', 'group', 1, 1, 30);
         INSERT INTO saved_albums VALUES ('b', 'group', 1, 1, 40);",
    )
    .execute(&database)
    .await
    .unwrap();
    database.close().await;

    let database = open_database(&path).await.unwrap();
    let jobs: Vec<(String, String)> = sqlx::query_as(
        "SELECT coalesce(recording_id, release_id), kind FROM storage_jobs ORDER BY 1",
    )
    .fetch_all(&database)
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
        .fetch_one(&database)
        .await
        .unwrap();
    assert!(!enabled);
}
