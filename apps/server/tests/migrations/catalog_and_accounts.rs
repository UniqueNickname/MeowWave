use super::*;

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
async fn soundcloud_migration_preserves_existing_catalog_and_likes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(44, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         VALUES ('owner', 'Owner', 'owner', 'test-hash', 'admin', 'active', 1, 0, 0);
         INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('track', 'Track', 'track', 'studio', 0, 1);
         INSERT INTO recording_sources VALUES ('source', 'track', 'youtube', 'abcdefghijk');
         INSERT INTO release_groups (id, title, sort_key, type, date_precision, created_at)
         VALUES ('group', 'Album', 'album', 'album', 'unknown', 0);
         INSERT INTO releases (id, group_id, title, date_precision, revision)
         VALUES ('edition', 'group', 'Album', 'unknown', 1);
         INSERT INTO release_tracks VALUES ('edition', 1, 1, 'track');
         INSERT INTO likes VALUES ('owner', 'track', 1, 1, 0);",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let key: String = sqlx::query_scalar(
        "SELECT external_key FROM recording_sources
         JOIN release_tracks USING (recording_id)
         JOIN likes ON likes.entity_id = recording_sources.recording_id
         WHERE recording_sources.id = 'source' AND likes.active = 1",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(key, "abcdefghijk");
    sqlx::query("INSERT INTO recording_sources VALUES ('second', 'track', 'soundcloud', '123456')")
        .execute(&database)
        .await
        .unwrap();
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&database)
        .await
        .unwrap()
        .is_empty());
    database.close().await;

    let database = open_database(&path).await.unwrap();
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recording_sources WHERE recording_id = 'track'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn migration_102_preserves_existing_identifiers_and_accepts_published_checksum() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(101, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES ('recording','Track','track','unknown',0,1);
         INSERT INTO catalog_external_ids (provider,entity_kind,external_id,recording_id)
         VALUES ('musicbrainz','recording','00000000-0000-0000-0000-000000000001','recording');",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let migrated = open_database(&path).await.unwrap();
    let checksum: String =
        sqlx::query_scalar("SELECT lower(hex(checksum)) FROM _sqlx_migrations WHERE version=102")
            .fetch_one(&migrated)
            .await
            .unwrap();
    assert_eq!(
        checksum,
        concat!(
            "3655a3d6e9af425345ee8874815fb2ad31d43cd8bdd18ac1f4",
            "6467004f5d65a9e72f9e82e31aa630549ef0ef73a67723"
        )
    );
    sqlx::query(
        "INSERT INTO catalog_external_ids
            (provider,entity_kind,external_id,recording_id,verified)
         VALUES ('spotify','recording','1234567890123456789012','recording',0)",
    )
    .execute(&migrated)
    .await
    .unwrap();
    migrated.close().await;

    let reopened = open_database(&path).await.unwrap();
    let providers: Vec<String> = sqlx::query_scalar(
        "SELECT provider FROM catalog_external_ids WHERE recording_id='recording' ORDER BY provider",
    )
    .fetch_all(&reopened)
    .await
    .unwrap();
    assert_eq!(providers, ["musicbrainz", "spotify"]);
}

#[tokio::test]
async fn desktop_capability_migration_grants_only_live_pre_mobile_windows_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(154, &mut previous).await.unwrap();
    sqlx::raw_sql("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at) VALUES ('owner','Owner','owner','hash','admin','active',1,0,0);
        INSERT INTO devices (id,user_id,name,platform,last_seen) VALUES ('pc','owner','PC','windows',0),('phone','owner','Phone','android',0),('revoked','owner','Revoked','windows',0);
        UPDATE devices SET revoked_at=1 WHERE id='revoked';
        INSERT INTO sessions (id,user_id,device_id,access_hash,refresh_hash,expires_at,access_expires_at,revoked_at) VALUES
        ('live','owner','pc',X'01',X'11',unixepoch('now')*1000+600000,unixepoch('now')*1000+600000,NULL),
        ('expired','owner','pc',X'02',X'12',1,1,NULL),
        ('logged-out','owner','pc',X'03',X'13',unixepoch('now')*1000+600000,unixepoch('now')*1000+600000,1),
        ('android','owner','phone',X'04',X'14',unixepoch('now')*1000+600000,unixepoch('now')*1000+600000,NULL),
        ('revoked','owner','revoked',X'05',X'15',unixepoch('now')*1000+600000,unixepoch('now')*1000+600000,NULL);")
        .execute(&mut previous).await.unwrap();
    previous.close().await.unwrap();
    let db = open_database(&path).await.unwrap();
    let trusted: Vec<String> =
        sqlx::query_scalar("SELECT id FROM sessions WHERE desktop_authorized=1 ORDER BY id")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(trusted, ["live"]);
    sqlx::query("INSERT INTO sessions(id,user_id,device_id,access_hash,refresh_hash,expires_at,access_expires_at) VALUES ('new','owner','pc',X'06',X'16',unixepoch('now')*1000+600000,unixepoch('now')*1000+600000)").execute(&db).await.unwrap();
    let new_trusted: bool =
        sqlx::query_scalar("SELECT desktop_authorized FROM sessions WHERE id='new'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(!new_trusted);
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&db)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn canonical_artist_name_migration_projects_existing_groups_without_rewriting_rows() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(170, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO artists (id,name,sort_key,created_at) VALUES
            ('root','幻音','幻音',1), ('member','Sān-Z','sān-z',2),
            ('other','Unverified','unverified',0);
         INSERT INTO artist_identity_members VALUES ('member','root',1,'{}',1);",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let names: Vec<(String, String)> =
        sqlx::query_as("SELECT id,name FROM canonical_artist_display_names ORDER BY id")
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(
        names,
        [
            ("member".into(), "Sān-Z".into()),
            ("other".into(), "Unverified".into()),
            ("root".into(), "Sān-Z".into()),
        ]
    );
    let original: String = sqlx::query_scalar("SELECT name FROM artists WHERE id='root'")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(original, "幻音");
    let canonical: String = sqlx::query_scalar(
        "SELECT canonical_id FROM artist_identity_members WHERE member_id='member'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(canonical, "root");
}
