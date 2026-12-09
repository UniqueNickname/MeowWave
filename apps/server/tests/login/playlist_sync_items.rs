use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, playlist_post, playlist_request, setup, sync_push, PASSWORD};

#[tokio::test]
async fn sync_push_removals_replays_receipts_and_isolates_failed_operations() {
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
    let (playlist, track, first, second) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    assert_eq!(
        playlist_post(
            &router,
            token,
            Uuid::new_v4(),
            &json!({"id":playlist,"title":"Mix"})
        )
        .await
        .0,
        StatusCode::CREATED
    );
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    let path = format!("/v1/me/playlists/{playlist}/items");
    for (item, version) in [(first, 1), (second, 2)] {
        assert_eq!(playlist_request(&router, &path, token, Uuid::new_v4(),
            &json!({"action":"insert","base_version":version,"item_id":item,"recording_id":track})).await.0,
            StatusCode::OK);
    }

    let remove = |id, seq, version, item| {
        json!({"op_id":id,"local_seq":seq,"kind":"playlist_item",
        "entity_id":playlist,"base_version":version,"payload":{"action":"remove","item_id":item}})
    };
    let (good, stale, blocked, next) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    let mut dependent = remove(blocked, 3, 4, second);
    dependent["depends_on"] = json!([stale]);
    let input = json!({"operations":[remove(good,1,3,first),remove(stale,2,3,second),dependent,remove(next,4,4,second)]});
    assert_eq!(
        sync_push(&router, "", &input).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut invalid = input.clone();
    invalid["operations"][1]["local_seq"] = json!(1);
    assert_eq!(
        sync_push(&router, token, &invalid).await.0,
        StatusCode::BAD_REQUEST
    );
    sqlx::query(
        "CREATE TRIGGER reject_batch_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, token, &input).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM change_log WHERE entity_key = ?")
        .bind(playlist.to_string())
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(before, 3);
    sqlx::query("DROP TRIGGER reject_batch_receipt")
        .execute(&database)
        .await
        .unwrap();
    let (status, body) = sync_push(&router, token, &input).await;
    assert_eq!(status, StatusCode::OK);
    let receipts = body["receipts"].as_array().unwrap();
    assert_eq!(
        receipts
            .iter()
            .map(|r| r["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["applied", "conflict", "blocked", "applied"]
    );
    assert_eq!(receipts[1]["version"], 4);
    assert_eq!(receipts[3]["version"], 5);
    let (direct_status, direct_receipt) = playlist_request(
        &router,
        &path,
        token,
        good,
        &json!({"action":"remove","base_version":3,"item_id":first}),
    )
    .await;
    assert_eq!(direct_status, StatusCode::OK);
    assert_eq!(direct_receipt["revision"], 4);
    let (_, retry) = sync_push(&router, token, &input).await;
    assert_eq!(retry["receipts"][0]["status"], "duplicate");
    assert_eq!(retry["receipts"][3]["status"], "duplicate");
    let mut changed = input.clone();
    changed["operations"][0]["payload"]["item_id"] = json!(second);
    let (_, mismatch) = sync_push(&router, token, &changed).await;
    assert_eq!(mismatch["receipts"][0]["code"], "IDEMPOTENCY_MISMATCH");
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let (status, foreign) = sync_push(&router, bob["access_token"].as_str().unwrap(), &input).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(foreign["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
    assert!(foreign["receipts"][0].get("current").is_none());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM change_log WHERE entity_key = ?")
        .bind(playlist.to_string())
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 5);
}

#[tokio::test]
async fn sync_push_inserts_rebase_onto_live_anchors_and_replay_once() {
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
    let (playlist, track, anchor, deleted, inserted, head) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    assert_eq!(
        playlist_post(
            &router,
            token,
            Uuid::new_v4(),
            &json!({"id":playlist,"title":"Mix"})
        )
        .await
        .0,
        StatusCode::CREATED
    );
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    let path = format!("/v1/me/playlists/{playlist}/items");
    for edit in [
        json!({"action":"insert","base_version":1,"item_id":anchor,"recording_id":track}),
        json!({"action":"insert","base_version":2,"item_id":deleted,"recording_id":track}),
        json!({"action":"remove","base_version":3,"item_id":deleted}),
    ] {
        assert_eq!(
            playlist_request(&router, &path, token, Uuid::new_v4(), &edit)
                .await
                .0,
            StatusCode::OK
        );
    }

    let insert = |seq, version, item, recording, after| {
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"playlist_item",
               "entity_id":playlist,"base_version":version,
               "payload":{"action":"insert","item_id":item,"recording_id":recording,"after_item_id":after}})
    };
    let batch = json!({"operations":[
        insert(1,3,inserted,track,Some(anchor)),
        insert(2,3,Uuid::new_v4(),track,Some(deleted)),
        insert(3,3,Uuid::new_v4(),track,None),
        insert(4,6,Uuid::new_v4(),track,Some(anchor)),
        insert(5,5,Uuid::new_v4(),Uuid::new_v4(),Some(anchor)),
        insert(6,5,head,track,None)
    ]});
    let (status, body) = sync_push(&router, token, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let receipts = body["receipts"].as_array().unwrap();
    assert_eq!(
        receipts
            .iter()
            .map(|r| r["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["applied", "conflict", "conflict", "conflict", "rejected", "applied"]
    );
    assert_eq!(receipts[0]["version"], 5);
    assert_eq!(receipts[1]["version"], 5);
    assert_eq!(receipts[4]["code"], "TRACK_NOT_FOUND");
    assert_eq!(receipts[5]["version"], 6);

    let (_, retry) = sync_push(&router, token, &batch).await;
    assert_eq!(retry["receipts"][0]["status"], "duplicate");
    assert_eq!(retry["receipts"][0]["version"], 5);
    assert_eq!(retry["receipts"][5]["status"], "duplicate");
    let key = Uuid::parse_str(batch["operations"][0]["op_id"].as_str().unwrap()).unwrap();
    let edit = json!({"action":"insert","base_version":3,"item_id":inserted,
                      "recording_id":track,"after_item_id":anchor});
    let (status, direct_receipt) = playlist_request(&router, &path, token, key, &edit).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(direct_receipt["revision"], 5);
    assert_eq!(
        playlist_request(&router, &path, token, Uuid::new_v4(), &edit)
            .await
            .0,
        StatusCode::CONFLICT
    );

    let order: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM playlist_items
        WHERE playlist_id = ? AND deleted_at IS NULL ORDER BY order_key",
    )
    .bind(playlist.to_string())
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(order, [head, anchor, inserted].map(|id| id.to_string()));
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM change_log WHERE entity_key = ? ORDER BY seq")
            .bind(playlist.to_string())
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(versions, [1, 2, 3, 4, 5, 6]);

    // Force consecutive keys, then attempt an insertion with an already used item ID.
    sqlx::query(
        "UPDATE playlist_items SET order_key = CASE WHEN id = ? THEN 1 ELSE 2 END
                 WHERE id IN (?, ?)",
    )
    .bind(head.to_string())
    .bind(head.to_string())
    .bind(anchor.to_string())
    .execute(&database)
    .await
    .unwrap();
    let batch = json!({"operations":[insert(7,6,inserted,track,Some(head))]});
    let (status, body) = sync_push(&router, token, &batch).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["receipts"][0]["status"], "conflict");
    let keys: Vec<i64> = sqlx::query_scalar(
        "SELECT order_key FROM playlist_items
        WHERE id IN (?, ?) ORDER BY order_key",
    )
    .bind(head.to_string())
    .bind(anchor.to_string())
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(keys, [1, 2]);
}

#[tokio::test]
async fn sync_push_moves_require_current_revision_and_replay_once() {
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
    let [playlist, track, first, second, deleted] = std::array::from_fn(|_| Uuid::new_v4());
    assert_eq!(
        playlist_post(
            &router,
            token,
            Uuid::new_v4(),
            &json!({"id":playlist,"title":"Mix"})
        )
        .await
        .0,
        StatusCode::CREATED
    );
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    let path = format!("/v1/me/playlists/{playlist}/items");
    for edit in [
        json!({"action":"insert","base_version":1,"item_id":first,"recording_id":track}),
        json!({"action":"insert","base_version":2,"item_id":second,"recording_id":track}),
        json!({"action":"insert","base_version":3,"item_id":deleted,"recording_id":track}),
        json!({"action":"remove","base_version":4,"item_id":deleted}),
    ] {
        assert_eq!(
            playlist_request(&router, &path, token, Uuid::new_v4(), &edit)
                .await
                .0,
            StatusCode::OK
        );
    }

    let operation = |seq, version, item, anchor: Option<Uuid>| {
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"playlist_item",
               "entity_id":playlist,"base_version":version,
               "payload":{"action":"move","item_id":item,"after_item_id":anchor}})
    };
    let batch = json!({"operations":[
        operation(1,5,second,Some(first)),
        operation(2,5,second,Some(first)),
        operation(3,6,first,Some(deleted)),
        operation(4,6,deleted,None),
        operation(5,6,first,Some(first))
    ]});
    sqlx::query(
        "CREATE TRIGGER reject_move_receipt BEFORE INSERT ON operation_receipts
         BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, token, &batch).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    sqlx::query("DROP TRIGGER reject_move_receipt")
        .execute(&database)
        .await
        .unwrap();

    let (status, body) = sync_push(&router, token, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let receipts = body["receipts"].as_array().unwrap();
    assert_eq!(receipts[0]["status"], "applied");
    assert_eq!(receipts[0]["version"], 6);
    for receipt in &receipts[1..4] {
        assert_eq!(receipt["status"], "conflict");
        assert_eq!(receipt["code"], "SYNC_CONFLICT");
        assert_eq!(receipt["current"]["revision"], 6);
    }
    assert_eq!(receipts[4]["status"], "rejected");
    assert_eq!(receipts[4]["code"], "VALIDATION_FAILED");

    let (_, retry) = sync_push(&router, token, &batch).await;
    assert_eq!(retry["receipts"][0]["status"], "duplicate");
    assert_eq!(retry["receipts"][0]["version"], 6);
    let mut changed = batch.clone();
    changed["operations"][0]["payload"]["after_item_id"] = json!(deleted);
    let (_, mismatch) = sync_push(&router, token, &changed).await;
    assert_eq!(mismatch["receipts"][0]["code"], "IDEMPOTENCY_MISMATCH");

    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let (status, foreign) = sync_push(&router, bob["access_token"].as_str().unwrap(), &batch).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(foreign["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
    assert!(foreign["receipts"][0].get("current").is_none());
    let order: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM playlist_items
         WHERE playlist_id = ? AND deleted_at IS NULL ORDER BY order_key",
    )
    .bind(playlist.to_string())
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(order, [first, second].map(|id| id.to_string()));
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM change_log WHERE entity_key = ? ORDER BY seq")
            .bind(playlist.to_string())
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(versions, [1, 2, 3, 4, 5, 6]);
}
