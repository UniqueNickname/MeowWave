use meowwave_server::{open_database, sqlite_options};
use sqlx::{Connection, SqliteConnection};

const PLAYLIST_ROWS: &str = "
    INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
    VALUES ('owner', 'Owner', 'owner', 'fixture', 'admin', 'active', 1, 0, 0);
    INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
    VALUES ('track', 'Track', 'track', 'studio', 0, 1);
    INSERT INTO playlists (id, user_id, title, revision)
    VALUES ('list', 'owner', 'Favorite tracks', 1);
    INSERT INTO playlist_items (id, user_id, playlist_id, recording_id, order_key)
    VALUES ('item', 'owner', 'list', 'track', 1);";

#[tokio::test]
async fn ordinary_playlist_insert_restore_and_delete_do_not_request_audio() {
    let directory = tempfile::tempdir().unwrap();
    let database = open_database(&directory.path().join("meowwave.sqlite"))
        .await
        .unwrap();
    sqlx::raw_sql(PLAYLIST_ROWS)
        .execute(&database)
        .await
        .unwrap();
    sqlx::raw_sql(
        "UPDATE playlist_items SET deleted_at=10 WHERE id='item';
        UPDATE playlist_items SET deleted_at=NULL WHERE id='item';
        UPDATE playlists SET deleted_at=20 WHERE id='list';",
    )
    .execute(&database)
    .await
    .unwrap();
    let active_intents: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_authorized_audio")
        .fetch_one(&database)
        .await
        .unwrap();
    let active_jobs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_jobs WHERE kind IN ('resolve','audio')
         AND status IN ('queued','running','retry')",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!((active_intents, active_jobs), (0, 0));
}

#[tokio::test]
async fn upgrade_retires_legacy_playlist_work_without_removing_history() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(119, &mut previous).await.unwrap();
    sqlx::raw_sql(PLAYLIST_ROWS)
        .execute(&mut previous)
        .await
        .unwrap();
    let job: String = sqlx::query_scalar(
        "SELECT id FROM storage_jobs WHERE recording_id='track' AND status='queued'",
    )
    .fetch_one(&mut previous)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO storage_nodes(id,credential_hash,endpoint,generation)
         VALUES ('node',zeroblob(32),'https://fixture.example',1);
         UPDATE storage_jobs SET status='running',node_id='node',lease_until=100,
             lease_generation=1,fence=7 WHERE recording_id='track';",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let lease: (String, Option<String>, Option<i64>, Option<i64>, i64) = sqlx::query_as(
        "SELECT status,node_id,lease_until,lease_generation,fence FROM storage_jobs WHERE id=?",
    )
    .bind(&job)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(lease, ("cancelled".into(), None, None, None, 7));
    let prior: String = sqlx::query_scalar(
        "SELECT prior_status FROM storage_unconfirmed_job_history WHERE job_id=?",
    )
    .bind(job)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(prior, "running");
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM playlist_items WHERE id='item'")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(items, 1);
}
