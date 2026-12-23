use std::time::Duration;

use axum::{
    http::{Method, StatusCode},
    Router,
};
use meowwave_server::{
    auth::auth_router, config::ServerConfig, open_database, restore::apply_pending_restore,
    run_snapshot_jobs,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

use super::{
    fixtures::seed_catalog,
    helpers::item_ids,
    support::{call, login, setup, user_id, with_operator},
};

async fn post(
    router: &Router,
    token: &str,
    path: &str,
    body: Option<Value>,
    expected: StatusCode,
) -> Value {
    let (status, value) = call(
        router,
        Method::POST,
        path,
        Some(token),
        Some(Uuid::new_v4()),
        body,
    )
    .await;
    assert_eq!(status, expected, "{value}");
    value
}

async fn playlist_order(db: &SqlitePool, playlist: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT recording_id FROM playlist_items WHERE playlist_id=? ORDER BY order_key",
    )
    .bind(playlist)
    .fetch_all(db)
    .await
    .unwrap()
}

async fn sync_epoch(db: &SqlitePool) -> String {
    sqlx::query_scalar("SELECT epoch FROM sync_state WHERE singleton=1")
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn restart_restore_preserves_a_fixed_station_and_its_saved_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.sqlite");
    let signing_key = dir.path().join("test-signing-key");
    let (db, router) = setup(dir.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &device.to_string()).await;
    let epoch = sync_epoch(&db).await;

    const STREAMS: &str = "/v1/me/recommendations/streams";
    let mut seed = json!({"kind":"radio","seed_kind":"artist","seed_id":"4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01"});
    let station = post(
        &router,
        &token,
        STREAMS,
        Some(seed.clone()),
        StatusCode::CREATED,
    )
    .await;
    let order = item_ids(station["items"].as_array().unwrap());
    assert!(!order.is_empty());
    assert_eq!(station["snapshot_revision"], 1);
    let station_id = station["station_id"].as_str().unwrap();
    let saved = post(
        &router,
        &token,
        &format!("/v1/me/recommendations/radios/{station_id}/snapshots/1/playlist"),
        Some(json!({"title":"Radio backup fixture"})),
        StatusCode::CREATED,
    )
    .await;
    let playlist_id = saved["id"].as_str().unwrap();
    assert_eq!(playlist_order(&db, playlist_id).await, order);

    let backup = post(
        &router,
        &token,
        "/v1/admin/backups",
        None,
        StatusCode::ACCEPTED,
    )
    .await;
    let backup_id = backup["id"].as_str().unwrap();
    // The actual backup worker is used, but no external catalog is constructed.
    let worker = tokio::spawn(run_snapshot_jobs(
        db.clone(),
        ServerConfig {
            embedding_cpu_time_ms: 2_000,
            embedding_memory_bytes: 64 * 1024 * 1024,
            embedding_concurrent_analyses: 1,
            embedding_enqueue_rate_per_minute: 10,
        },
    ));
    let ready = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let state: String = sqlx::query_scalar("SELECT state FROM backups WHERE id=?")
                .bind(backup_id)
                .fetch_one(&db)
                .await
                .unwrap();
            if state != "queued" {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await;
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    assert_eq!(ready.unwrap(), "ready");

    // Establish that the live DB actually diverged before restoring.
    seed["refresh_radio"] = json!(true);
    let refreshed = post(
        &router,
        &token,
        STREAMS,
        Some(seed.clone()),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(refreshed["station_id"], station_id);
    assert_eq!(refreshed["snapshot_revision"], 2);
    sqlx::query("UPDATE playlists SET title='Edited after the backup' WHERE id=?")
        .bind(playlist_id)
        .execute(&db)
        .await
        .unwrap();

    let plan = post(
        &router,
        &token,
        &format!("/v1/admin/backups/{backup_id}/restore-plan"),
        None,
        StatusCode::CREATED,
    )
    .await;
    let plan_id = plan["id"].as_str().unwrap();
    let restore = post(
        &router,
        &token,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        None,
        StatusCode::ACCEPTED,
    )
    .await;
    let restore_id = restore["id"].as_str().unwrap();
    drop(router);
    db.close().await;

    assert!(apply_pending_restore(&path).await.unwrap());
    assert!(
        !apply_pending_restore(&path).await.unwrap(),
        "a second restart must not repeat restore"
    );
    let db = open_database(&path).await.unwrap();
    assert_ne!(sync_epoch(&db).await, epoch);
    let state: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
        .bind(restore_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(state, "succeeded");
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(violations, 0);

    let router = auth_router(db.clone(), &signing_key).await.unwrap();
    let router = with_operator(router, db.clone());
    let token = login(&router, "Владелец", device).await;
    seed["refresh_radio"] = json!(false);
    let restored = post(&router, &token, STREAMS, Some(seed), StatusCode::CREATED).await;
    assert_eq!(restored["station_id"], station_id);
    assert_eq!(restored["snapshot_revision"], 1);
    assert_eq!(item_ids(restored["items"].as_array().unwrap()), order);
    let title: String = sqlx::query_scalar("SELECT title FROM playlists WHERE id=?")
        .bind(playlist_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(title, "Radio backup fixture");
    assert_eq!(playlist_order(&db, playlist_id).await, order);
    drop(router);
    db.close().await;
}
