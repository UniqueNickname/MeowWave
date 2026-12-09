use super::*;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn text_cache_migration_is_idempotent_on_repeated_run() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("lyrics.sqlite");
        let mut database = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        // First run applies all migrations (0001…0019).
        sqlx::migrate!().run(&mut database).await.unwrap();
        let first_tables: usize = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='text_cache'",
        )
        .fetch_one(&mut database)
        .await
        .unwrap()
        .try_into()
        .unwrap();
        assert_eq!(first_tables, 1);
        database.close().await.unwrap();

        // Second run: all migrations already applied → no-op, idempotent.
        let mut database = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(false),
        )
        .await
        .unwrap();
        sqlx::migrate!().run(&mut database).await.unwrap();
        let second_tables: usize = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='text_cache'",
        )
        .fetch_one(&mut database)
        .await
        .unwrap()
        .try_into()
        .unwrap();
        assert_eq!(second_tables, 1);
        // Composite PK prevents duplicate (recording_id, provider, locale, version).
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        sqlx::query(
            "INSERT INTO text_cache (recording_id, provider, locale, version, payload, expires_at, offset_ms)
             VALUES ('rec-1', 'provider-a', 'en', 'v1', '{}', ?, 0)",
        )
        .bind(now as i64)
        .execute(&mut database)
        .await
        .unwrap();
        // Same key again → composite PK rejects (ON CONFLICT or primary key violation).
        let duplicate = sqlx::query(
            "INSERT INTO text_cache (recording_id, provider, locale, version, payload, expires_at, offset_ms)
             VALUES ('rec-1', 'provider-a', 'en', 'v1', '{}', ?, 0)",
        )
        .bind(now as i64)
        .execute(&mut database)
        .await;
        assert!(duplicate.is_err());
        database.close().await.unwrap();
    });
}

#[test]
fn lyrics_module_exports_stable_error_codes() {
    // Verify the error enum serializes with stable SCREAMING_SNAKE_CASE codes.
    let json = serde_json::to_value(LyricsError::LyricsUnavailable).unwrap();
    assert_eq!(json, serde_json::json!("LYRICS_UNAVAILABLE"));
    let json = serde_json::to_value(LyricsError::LyricsCacheExpired).unwrap();
    assert_eq!(json, serde_json::json!("LYRICS_CACHE_EXPIRED"));
    let json = serde_json::to_value(LyricsError::LyricsLicenseDenied).unwrap();
    assert_eq!(json, serde_json::json!("LYRICS_LICENSE_DENIED"));
    let json = serde_json::to_value(LyricsError::LyricsProviderDisabled).unwrap();
    assert_eq!(json, serde_json::json!("LYRICS_PROVIDER_DISABLED"));
}
