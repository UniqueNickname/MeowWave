use super::*;
use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn local_copy_precedes_provider_and_absent_copy_does_not_block() {
    // Minimal schema for the production selection statements. The real
    // migration is also exercised by the regular server database tests.
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(
        "CREATE TABLE devices(id TEXT PRIMARY KEY,revoked_at INTEGER);
         CREATE TABLE users(id TEXT PRIMARY KEY,status TEXT);
         CREATE TABLE device_availability(user_id TEXT,device_id TEXT,recording_id TEXT,state TEXT);
         CREATE TABLE recordings(id TEXT,merged_to TEXT);
         CREATE TABLE storage_nodes(id TEXT,forgotten INTEGER,role TEXT);
         CREATE TABLE storage_lyrics_candidates(asset_id TEXT,recording_id TEXT,
            audio_digest TEXT,query TEXT,node_id TEXT,generation INTEGER,endpoint TEXT,last_heartbeat INTEGER);
         CREATE TABLE storage_lyrics(node_id TEXT,asset_id TEXT,generation INTEGER,query TEXT,
            status TEXT,next_attempt_at INTEGER);
         CREATE TABLE storage_deletions(node_id TEXT,object_key TEXT,completed_at INTEGER);
         CREATE TABLE storage_objects(node_id TEXT,object_key TEXT,verified_at INTEGER);
         CREATE TABLE storage_audio_objects(asset_id TEXT,node_id TEXT,PRIMARY KEY(asset_id,node_id));
         INSERT INTO devices VALUES ('device',NULL),('other',NULL);
         INSERT INTO users VALUES ('user','active');
         INSERT INTO recordings VALUES ('old','recording'),('recording',NULL);
         INSERT INTO device_availability VALUES ('user','device','old','available');
         INSERT INTO storage_nodes VALUES ('node',0,'builtin');
         INSERT INTO storage_lyrics_candidates
            VALUES ('asset','recording','audio','{}','node',1,'https://storage.example',100000);
         INSERT INTO storage_audio_objects VALUES ('asset','node');
         INSERT INTO storage_objects VALUES ('node','audio',100000);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../migrations/0100_storage_lyrics_upload.sql"
    ))
    .execute(&mut db)
    .await
    .unwrap();
    let grant: Option<Candidate> = sqlx::query_as(CANDIDATES)
        .bind("user")
        .bind("device")
        .bind(100000_i64)
        .bind(None::<String>)
        .bind("")
        .fetch_optional(&mut db)
        .await
        .unwrap();
    assert_eq!(grant.unwrap().recording_id, "recording");
    // An audio-only Worker cannot receive a client lyrics upload.
    sqlx::query("UPDATE storage_nodes SET role='external' WHERE id='node'")
        .execute(&mut db)
        .await
        .unwrap();
    let external: Option<Candidate> = sqlx::query_as(CANDIDATES)
        .bind("user")
        .bind("device")
        .bind(100000_i64)
        .bind(None::<String>)
        .bind("")
        .fetch_optional(&mut db)
        .await
        .unwrap();
    assert!(external.is_none());
    sqlx::query("UPDATE storage_nodes SET role='builtin' WHERE id='node'")
        .execute(&mut db)
        .await
        .unwrap();
    let other: Option<Candidate> = sqlx::query_as(CANDIDATES)
        .bind("user")
        .bind("other")
        .bind(100000_i64)
        .bind(None::<String>)
        .bind("")
        .fetch_optional(&mut db)
        .await
        .unwrap();
    assert!(other.is_none());
    let provider: Option<(String, String, String, String)> =
        sqlx::query_as(super::super::PROVIDER_NEXT)
            .bind("node")
            .bind(1_i64)
            .bind(100000_i64)
            .fetch_optional(&mut db)
            .await
            .unwrap();
    assert!(provider.is_none(), "new audio gets a short local grace");
    sqlx::query("INSERT INTO storage_lyrics_upload_presence VALUES ('device',140000)")
        .execute(&mut db)
        .await
        .unwrap();
    let provider: Option<(String, String, String, String)> =
        sqlx::query_as(super::super::PROVIDER_NEXT)
            .bind("node")
            .bind(1_i64)
            .bind(140000_i64)
            .fetch_optional(&mut db)
            .await
            .unwrap();
    assert!(provider.is_none(), "live client has priority");
    sqlx::query("INSERT INTO storage_lyrics_upload_skips VALUES ('device','node','asset',740000)")
        .execute(&mut db)
        .await
        .unwrap();
    let provider: Option<(String, String, String, String)> =
        sqlx::query_as(super::super::PROVIDER_NEXT)
            .bind("node")
            .bind(1_i64)
            .bind(140000_i64)
            .fetch_optional(&mut db)
            .await
            .unwrap();
    assert_eq!(provider.unwrap().0, "asset");
    sqlx::query("DELETE FROM storage_lyrics_upload_skips")
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO storage_lyrics VALUES ('node','asset',1,'{}','ready',0)")
        .execute(&mut db)
        .await
        .unwrap();
    let grant: Option<Candidate> = sqlx::query_as(CANDIDATES)
        .bind("user")
        .bind("device")
        .bind(140000_i64)
        .bind(None::<String>)
        .bind("")
        .fetch_optional(&mut db)
        .await
        .unwrap();
    assert!(grant.is_none(), "never overwrite ready lyrics");
}
