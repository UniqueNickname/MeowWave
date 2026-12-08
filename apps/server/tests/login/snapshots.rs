use axum::http::Method;
use axum::http::StatusCode;
use meowwave_server::auth::auth_router;
use meowwave_server::open_database;
use serde_json::json;
use uuid::Uuid;

use super::support::{
    login, playlist_post, playlist_request, protected, set_like, setup, snapshot_post,
    snapshot_post_at, PASSWORD,
};

#[tokio::test]
async fn sync_snapshot_freezes_catalog_and_owned_playlists_then_resumes_pull() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let owner = owner["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let recording = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Before sync', 'before sync', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    let playlist = Uuid::new_v4();
    for (token, id, title) in [(owner, playlist, "Mine"), (bob, Uuid::new_v4(), "Hidden")] {
        assert_eq!(
            playlist_post(
                &router,
                token,
                Uuid::new_v4(),
                &json!({"id":id,"title":title})
            )
            .await
            .0,
            StatusCode::CREATED
        );
    }
    let playlist_path = format!("/v1/me/playlists/{playlist}/items");
    let position = Uuid::new_v4();
    let item =
        json!({"action":"insert","base_version":1,"item_id":position,"recording_id":recording});
    assert_eq!(
        playlist_request(&router, &playlist_path, owner, Uuid::new_v4(), &item)
            .await
            .0,
        StatusCode::OK
    );

    let key = Uuid::new_v4();
    sqlx::query(
        "CREATE TRIGGER reject_snapshot_entry BEFORE INSERT ON sync_snapshot_entries
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        snapshot_post(&router, owner, key).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM sync_snapshots")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);
    sqlx::query("DROP TRIGGER reject_snapshot_entry")
        .execute(&database)
        .await
        .unwrap();
    let created = snapshot_post(&router, owner, key).await;
    assert_eq!(created.0, StatusCode::CREATED);
    let id = created.1["id"].as_str().unwrap();
    let path = format!("/v1/sync/snapshots/{id}");
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("{path}?limit=1"),
        Some(owner),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["entity_id"], recording.to_string());
    assert_eq!(page["items"][0]["payload"]["title"], "Before sync");
    assert_eq!(page["has_more"], true);
    assert_eq!(
        protected(&router, Method::GET, &path, Some(bob)).await.0,
        StatusCode::NOT_FOUND
    );

    let removed = json!({"action":"remove","base_version":2,"item_id":position});
    assert_eq!(
        playlist_request(&router, &playlist_path, owner, Uuid::new_v4(), &removed)
            .await
            .0,
        StatusCode::OK
    );
    drop(router);
    database.close().await;
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let router = auth_router(database.clone(), &directory.path().join("test-signing-key"))
        .await
        .unwrap();
    assert_eq!(snapshot_post(&router, owner, key).await, created);
    let second = format!(
        "{path}?cursor={}",
        page["next_page_cursor"].as_str().unwrap()
    );
    let (status, tail) = protected(&router, Method::GET, &second, Some(owner)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(tail["has_more"], false);
    assert_eq!(tail["items"].as_array().unwrap().len(), 2);
    assert_eq!(tail["items"][0]["payload"]["item_count"], 1);
    assert_eq!(tail["items"][1]["entity_id"], position.to_string());
    assert_eq!(tail["items"][1]["payload"]["position"], 0);
    let pull = format!(
        "/v1/sync/pull?cursor={}",
        created.1["snapshot_cursor"].as_str().unwrap()
    );
    let (status, delta) = protected(&router, Method::GET, &pull, Some(owner)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(delta["items"].as_array().unwrap().len(), 1);
    assert_eq!(delta["items"][0]["payload"]["item_count"], 0);

    let newer = snapshot_post(&router, owner, Uuid::new_v4()).await;
    assert_eq!(newer.0, StatusCode::CREATED);
    let wrong = format!(
        "/v1/sync/snapshots/{}?cursor={}",
        newer.1["id"].as_str().unwrap(),
        page["next_page_cursor"].as_str().unwrap()
    );
    assert_eq!(
        protected(&router, Method::GET, &wrong, Some(owner)).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        snapshot_post(&router, owner, Uuid::new_v4()).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );

    sqlx::query("UPDATE sync_snapshots SET expires_at = 0")
        .execute(&database)
        .await
        .unwrap();
    let (status, problem) = protected(&router, Method::GET, &path, Some(owner)).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (StatusCode::GONE, Some("CURSOR_EXPIRED"))
    );
}

#[tokio::test]
async fn sync_snapshot_pages_ten_thousand_playlist_positions_in_order() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let (recording, playlist) = (Uuid::new_v4(), Uuid::new_v4());
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        playlist_post(
            &router,
            token,
            Uuid::new_v4(),
            &json!({"id":playlist,"title":"Large"})
        )
        .await
        .0,
        StatusCode::CREATED
    );
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 10000)
                 INSERT INTO playlist_items (id, user_id, playlist_id, recording_id, order_key)
                 SELECT printf('00000000-0000-4000-8000-%012x', i), p.user_id, p.id, ?, i * 1024
                 FROM n CROSS JOIN playlists p WHERE p.id = ?",
    )
    .bind(recording.to_string())
    .bind(playlist.to_string())
    .execute(&database)
    .await
    .unwrap();

    let (status, snapshot) = snapshot_post(&router, token, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::CREATED);
    let path = format!(
        "/v1/sync/snapshots/{}?limit=250",
        snapshot["id"].as_str().unwrap()
    );
    let mut next = path.clone();
    let mut position = 0;
    loop {
        let (status, page) = protected(&router, Method::GET, &next, Some(token)).await;
        assert_eq!(status, StatusCode::OK);
        let items = page["items"].as_array().unwrap();
        assert!(items.len() <= 250);
        for item in items.iter().filter(|item| item["kind"] == "playlist_item") {
            assert_eq!(item["payload"]["position"], position);
            position += 1;
        }
        match page["next_page_cursor"].as_str() {
            Some(cursor) => {
                assert_eq!(page["has_more"], true);
                assert!(position < 10_000);
                next = format!("{path}&cursor={cursor}");
            }
            None => {
                assert_eq!(page["has_more"], false);
                break;
            }
        }
    }
    assert_eq!(position, 10_000);
}

#[tokio::test]
async fn snapshot_recovers_private_like_versions_and_resumes_matching_pull() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let owner = owner["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let [first, second] = [Uuid::from_u128(1), Uuid::from_u128(2)];
    for id in [first, second] {
        sqlx::query(
            "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                     VALUES (?, 'Track', 'track', 'original', 0, 1)",
        )
        .bind(id.to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    let feed = "/v1/sync/pull?include_likes=true";
    let (_, start) = protected(&router, Method::GET, feed, Some(owner)).await;
    let active = set_like(&router, owner, first, Uuid::new_v4(), true, 0).await;
    assert_eq!(active.0, StatusCode::OK);
    assert_eq!(
        set_like(&router, owner, second, Uuid::new_v4(), true, 0)
            .await
            .0,
        StatusCode::OK
    );
    let removed = set_like(&router, owner, second, Uuid::new_v4(), false, 1).await;
    assert_eq!(removed.0, StatusCode::OK);
    assert_eq!(
        set_like(&router, bob, second, Uuid::new_v4(), true, 0)
            .await
            .0,
        StatusCode::OK
    );
    let mut transaction = database.begin().await.unwrap();
    sqlx::query("UPDATE sync_state SET retained_through = (SELECT max(seq) FROM change_log)")
        .execute(&mut *transaction)
        .await
        .unwrap();
    sqlx::query("DELETE FROM change_log")
        .execute(&mut *transaction)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    let expired = format!("{feed}&cursor={}", start["next_cursor"].as_str().unwrap());
    assert_eq!(
        protected(&router, Method::GET, &expired, Some(owner))
            .await
            .0,
        StatusCode::GONE
    );

    let key = Uuid::new_v4();
    let create = "/v1/sync/snapshots?include_likes=true";
    let frozen = snapshot_post_at(&router, owner, key, create).await;
    assert_eq!(frozen.0, StatusCode::CREATED);
    let update = set_like(&router, owner, first, Uuid::new_v4(), false, 1).await;
    assert_eq!(update.0, StatusCode::OK);
    assert_eq!(snapshot_post_at(&router, owner, key, create).await, frozen);
    let (status, error) = snapshot_post(&router, owner, key).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");
    let page = format!("/v1/sync/snapshots/{}", frozen.1["id"].as_str().unwrap());
    assert_eq!(
        protected(&router, Method::GET, &page, Some(bob)).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, head) = protected(
        &router,
        Method::GET,
        &format!("{page}?limit=3"),
        Some(owner),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(head["has_more"], true);
    assert_eq!(
        head["items"][2],
        json!({"seq":3,"scope":"personal","kind":"like","entity_id":first,
        "version":1,"action":"upsert","payload":active.1})
    );
    let next = format!(
        "{page}?cursor={}",
        head["next_page_cursor"].as_str().unwrap()
    );
    let (_, tail) = protected(&router, Method::GET, &next, Some(owner)).await;
    assert_eq!(tail["has_more"], false);
    assert_eq!(
        tail["items"],
        json!([{"seq":4,"scope":"personal","kind":"like","entity_id":second,
        "version":2,"action":"upsert","payload":removed.1}])
    );

    let legacy = snapshot_post(&router, owner, Uuid::new_v4()).await;
    assert_eq!(legacy.0, StatusCode::CREATED);
    let legacy_page = format!("/v1/sync/snapshots/{}", legacy.1["id"].as_str().unwrap());
    let (_, legacy_page) = protected(&router, Method::GET, &legacy_page, Some(owner)).await;
    assert_eq!(legacy_page["items"].as_array().unwrap().len(), 2);
    let cursor = frozen.1["snapshot_cursor"].as_str().unwrap();
    let (status, changes) = protected(
        &router,
        Method::GET,
        &format!("{feed}&cursor={cursor}"),
        Some(owner),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changes["items"].as_array().unwrap().len(), 1);
    assert_eq!(changes["items"][0]["payload"], update.1);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("/v1/sync/pull?cursor={cursor}"),
            Some(owner)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}
