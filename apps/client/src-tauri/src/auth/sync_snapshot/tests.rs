use super::*;
use crate::auth::api;
use serde_json::json;

fn row(seq: u32, title: &str) -> SnapshotRow {
    let id = Uuid::new_v4();
    serde_json::from_value(json!({
        "seq": seq, "scope":"catalog", "kind":"recording", "entity_id":id,
        "version":1, "action":"upsert", "payload":{"id":id,"title":title}
    }))
    .unwrap()
}

#[test]
fn snapshots_replace_the_cache_and_cursor_only_after_all_pages_succeed() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cache.sqlite");
        let mut cache = Cache::open(&path).await.unwrap();
        cache.stage(vec![row(1, "Old")]).await.unwrap();
        cache.publish("old-cursor").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE outbox (pending TEXT); INSERT INTO outbox VALUES ('local operation');",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        drop(cache);

        let mut download = Cache::open(&path).await.unwrap();
        download.stage(vec![row(1, "Partial")]).await.unwrap();
        assert_eq!(
            download.stage(vec![row(3, "Missing page")]).await,
            Err(AuthError::UnexpectedResponse)
        );
        drop(download);
        let mut cache = Cache::open(&path).await.unwrap();
        assert_eq!(
            visible(&mut cache).await,
            ("Old".to_owned(), "old-cursor".to_owned())
        );

        cache.stage(vec![row(1, "New")]).await.unwrap();
        sqlx::query(
            "CREATE TRIGGER reject_cursor BEFORE UPDATE ON sync_state
                     BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(
            cache.publish("new-cursor").await,
            Err(AuthError::SyncStorageUnavailable)
        );
        assert_eq!(
            visible(&mut cache).await,
            ("Old".to_owned(), "old-cursor".to_owned())
        );
        sqlx::query("DROP TRIGGER reject_cursor")
            .execute(&mut cache.database)
            .await
            .unwrap();
        cache.publish("new-cursor").await.unwrap();
        drop(cache);

        let mut cache = Cache::open(&path).await.unwrap();
        assert_eq!(
            visible(&mut cache).await,
            ("New".to_owned(), "new-cursor".to_owned())
        );
        let pending: String = sqlx::query_scalar("SELECT pending FROM outbox")
            .fetch_one(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(pending, "local operation");
    });
}

async fn visible(cache: &mut Cache) -> (String, String) {
    sqlx::query_as("SELECT json_extract(payload, '$.title'), cursor FROM cached_entities CROSS JOIN sync_state")
        .fetch_one(&mut cache.database).await.unwrap()
}

#[test]
fn local_snapshot_path_is_scoped_to_account_and_server() {
    let first = api::server_url("https://music.example/").unwrap();
    let second = api::server_url("https://music.example/another").unwrap();
    let account = Uuid::new_v4();
    let path = profile_path(Path::new("root"), &first, account);
    assert_eq!(path, profile_path(Path::new("root"), &first, account));
    assert_ne!(path, profile_path(Path::new("root"), &second, account));
    assert_ne!(
        path,
        profile_path(Path::new("root"), &first, Uuid::new_v4())
    );
}
