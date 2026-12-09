use meowwave_server::{open_database, sqlite_options};
use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn upgrades_storage_registry_without_losing_catalog() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(50, &mut previous).await.unwrap();
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('track', 'Track', 'track', 'studio', 0, 1)",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let policy: (bool, i64) =
        sqlx::query_as("SELECT auto_fill_enabled, revision FROM storage_policy")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(policy, (false, 1));

    sqlx::query(
        "INSERT INTO storage_jobs (id, recording_id, kind, created_at)
         VALUES ('intent', 'track', 'resolve', 0)",
    )
    .execute(&database)
    .await
    .unwrap();
    assert!(sqlx::query(
        "INSERT INTO storage_jobs (id, recording_id, kind, created_at)
         VALUES ('duplicate', 'track', 'resolve', 0)",
    )
    .execute(&database)
    .await
    .is_err());

    assert!(
        sqlx::query("UPDATE storage_jobs SET status = 'running' WHERE id = 'intent'",)
            .execute(&database)
            .await
            .is_err()
    );

    sqlx::query(
        "INSERT INTO storage_nodes (id, credential_hash, endpoint, generation, last_heartbeat)
         VALUES ('node', zeroblob(32), 'https://storage.example', 1, 0)",
    )
    .execute(&database)
    .await
    .unwrap();
    let digest = "a".repeat(64);
    sqlx::query(
        "INSERT INTO storage_objects (node_id, object_key, size_bytes, generation, status, verified_at)
         VALUES ('node', ?, 10, 1, 'ready', 1)",
    )
    .bind(&digest)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("UPDATE storage_nodes SET last_heartbeat = NULL, generation = 2")
        .execute(&database)
        .await
        .unwrap();
    database.close().await;

    let database = open_database(&path).await.unwrap();
    let object: (String, i64) = sqlx::query_as("SELECT status, generation FROM storage_objects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(object, ("ready".to_owned(), 1));
    let title: String = sqlx::query_scalar("SELECT title FROM recordings WHERE id = 'track'")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(title, "Track");
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&database)
        .await
        .unwrap()
        .is_empty());
}
