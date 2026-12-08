use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, playlist_post, playlist_request, protected, setup, PASSWORD};

#[tokio::test]
async fn playlist_items_keep_order_and_reject_stale_versions() {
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
    let (playlist, recording, first, second) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    let path = format!("/v1/me/playlists/{playlist}/items");
    let key = Uuid::new_v4();
    assert_eq!(
        playlist_post(
            &router,
            token,
            key,
            &json!({"id": playlist, "title": "Список"})
        )
        .await
        .0,
        StatusCode::CREATED
    );
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
        VALUES (?, 'Демо', 'демо', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    let body = json!({"action":"insert","base_version":1,"item_id":first,"recording_id":recording});
    let saved = playlist_request(&router, &path, token, key, &body).await;
    assert_eq!(saved.0, StatusCode::OK);
    assert_eq!(saved.1["revision"], 2);
    assert_eq!(
        playlist_request(&router, &path, token, key, &body).await,
        saved
    );
    sqlx::query("UPDATE playlist_items SET order_key = 1")
        .execute(&database)
        .await
        .unwrap();
    let body =
        json!({"action":"insert","base_version":2,"item_id":second,"recording_id":recording});
    assert_eq!(
        playlist_request(&router, &path, token, Uuid::new_v4(), &body)
            .await
            .0,
        StatusCode::OK
    );
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("{path}?version=2"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "SYNC_CONFLICT");
    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("{path}?version=3&limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(page["items"][0]["id"], second.to_string());
    assert_eq!(page["items"][0]["recording"]["title"], "Демо");
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = protected(
        &router,
        Method::GET,
        &format!("{path}?version=3&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(next["items"][0]["id"], first.to_string());
    assert_eq!(next["items"][0]["position"], 1);
    let move_key = Uuid::new_v4();
    let move_item = json!({"action":"move","base_version":3,"item_id":first});
    sqlx::query("UPDATE playlist_items SET order_key = 1 WHERE id = ?")
        .bind(second.to_string())
        .execute(&database)
        .await
        .unwrap();
    let moved = playlist_request(&router, &path, token, move_key, &move_item).await;
    assert_eq!(moved.0, StatusCode::OK);
    assert_eq!(moved.1["revision"], 4);
    assert_eq!(moved.1["item_count"], 2);
    assert_eq!(
        playlist_request(&router, &path, token, move_key, &move_item).await,
        moved
    );
    assert_eq!(
        playlist_request(&router, &path, token, Uuid::new_v4(), &move_item)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (_, reordered) = protected(
        &router,
        Method::GET,
        &format!("{path}?version=4"),
        Some(token),
    )
    .await;
    assert_eq!(reordered["items"][0]["id"], first.to_string());
    assert_eq!(reordered["items"][1]["id"], second.to_string());
    let move_after =
        json!({"action":"move","base_version":4,"item_id":first,"after_item_id":second});
    assert_eq!(
        playlist_request(&router, &path, token, Uuid::new_v4(), &move_after)
            .await
            .0,
        StatusCode::OK
    );
    let (_, reordered) = protected(
        &router,
        Method::GET,
        &format!("{path}?version=5"),
        Some(token),
    )
    .await;
    assert_eq!(reordered["items"][0]["id"], second.to_string());
    assert_eq!(reordered["items"][1]["id"], first.to_string());
    let remove = json!({"action":"remove","base_version":5,"item_id":second});
    let removal_key = Uuid::new_v4();
    sqlx::query(
        "CREATE TRIGGER reject_item_receipt BEFORE INSERT ON playlist_item_receipts
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        playlist_request(&router, &path, token, removal_key, &remove)
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{path}?version=5"),
            Some(token)
        )
        .await
        .1["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    sqlx::query("DROP TRIGGER reject_item_receipt")
        .execute(&database)
        .await
        .unwrap();
    let removed = playlist_request(&router, &path, token, removal_key, &remove).await;
    assert_eq!(removed.0, StatusCode::OK);
    assert_eq!(removed.1["revision"], 6);
    assert_eq!(removed.1["item_count"], 1);
    assert_eq!(
        playlist_request(&router, &path, token, removal_key, &remove).await,
        removed
    );
    assert_eq!(
        playlist_request(&router, &path, token, Uuid::new_v4(), &remove)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (_, remaining) = protected(
        &router,
        Method::GET,
        &format!("{path}?version=6"),
        Some(token),
    )
    .await;
    assert_eq!(remaining["items"][0]["id"], first.to_string());
    assert_eq!(remaining["items"][0]["position"], 0);
    let deleted_anchor =
        json!({"action":"move","base_version":6,"item_id":first,"after_item_id":second});
    assert_eq!(
        playlist_request(&router, &path, token, Uuid::new_v4(), &deleted_anchor)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let deleted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM playlist_items WHERE deleted_at IS NOT NULL")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(deleted, 1);
}

#[tokio::test]
async fn creates_private_playlists_idempotently_and_rolls_back_without_a_receipt() {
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
    let bob = bob["access_token"].as_str();
    let key = Uuid::new_v4();
    let input = json!({"id": Uuid::new_v4(), "title": "Вечер", "description": "Для себя"});
    let path = "/v1/me/playlists";

    sqlx::query(
        "CREATE TRIGGER fail_playlist_receipt BEFORE INSERT ON playlist_receipts
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        playlist_post(&router, owner, key, &input).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM playlists), (SELECT count(*) FROM change_log)",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0));
    sqlx::query("DROP TRIGGER fail_playlist_receipt")
        .execute(&database)
        .await
        .unwrap();

    let (first, retry) = tokio::join!(
        playlist_post(&router, owner, key, &input),
        playlist_post(&router, owner, key, &input)
    );
    assert_eq!(first, retry);
    assert_eq!(first.0, StatusCode::CREATED);
    assert_eq!(
        first.1,
        json!({"id": input["id"], "title": "Вечер", "description": "Для себя", "revision": 1, "item_count": 0})
    );
    let mut changed = input.clone();
    changed["title"] = json!("Другое название");
    let (status, error) = playlist_post(&router, owner, key, &changed).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE audience_id IS NOT NULL AND kind = 'playlist'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(events, 1);

    let detail = format!("{path}/{}", input["id"].as_str().unwrap());
    assert_eq!(
        protected(&router, Method::GET, &detail, Some(owner))
            .await
            .1,
        first.1
    );
    let (status, error) = protected(&router, Method::GET, &detail, bob).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "PLAYLIST_NOT_FOUND");
    assert_eq!(
        protected(&router, Method::GET, path, bob).await.1["items"],
        json!([])
    );

    let second = json!({"id": Uuid::new_v4(), "title": "Утро"});
    assert_eq!(
        playlist_post(&router, owner, Uuid::new_v4(), &second)
            .await
            .0,
        StatusCode::CREATED
    );
    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("{path}?limit=1"),
        Some(owner),
    )
    .await;
    let cursor = page["next_cursor"].as_str().unwrap();
    let next = format!("{path}?cursor={cursor}");
    let (_, result) = protected(&router, Method::GET, &next, Some(owner)).await;
    assert_eq!(result["has_more"], false);
    assert_ne!(page["items"][0]["id"], result["items"][0]["id"]);
    assert_eq!(
        protected(&router, Method::GET, &next, bob).await.0,
        StatusCode::BAD_REQUEST
    );
}
