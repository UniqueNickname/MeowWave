use meowwave_server::{open_database, sqlite_options};
use sqlx::{Connection, SqliteConnection};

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
