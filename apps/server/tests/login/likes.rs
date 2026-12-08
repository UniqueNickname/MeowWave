use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, protected, set_like, setup, sync_push, PASSWORD};

#[tokio::test]
async fn sync_push_likes_reuse_versions_and_receipts() {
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
    let track = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();

    let [first, already, stale, blocked, remove, missing, invalid] =
        std::array::from_fn(|_| Uuid::new_v4());
    let like = |id, seq, track, version, active| {
        json!({"op_id":id,"local_seq":seq,"kind":"like",
        "entity_id":track,"base_version":version,"payload":{"active":active}})
    };
    let mut dependent = like(blocked, 4, track, 1, false);
    dependent["depends_on"] = json!([stale]);
    let mut unlike = like(remove, 5, track, 1, false);
    unlike["depends_on"] = json!([already]);
    let mut invalid_payload = like(invalid, 7, track, 2, true);
    invalid_payload["payload"]["user_id"] = json!(Uuid::new_v4());
    let batch = json!({"operations":[
        like(first,1,track,0,true),like(already,2,track,0,true),like(stale,3,track,0,false),
        dependent,unlike,like(missing,6,Uuid::new_v4(),0,true),invalid_payload
    ]});
    assert_eq!(
        sync_push(&router, "", &batch).await.0,
        StatusCode::UNAUTHORIZED
    );
    sqlx::query(
        "CREATE TRIGGER reject_like_sync_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, owner, &batch).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM likes), (SELECT count(*) FROM like_receipts),
                (SELECT count(*) FROM change_log WHERE kind = 'like')",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0, 0));
    sqlx::query("DROP TRIGGER reject_like_sync_receipt")
        .execute(&database)
        .await
        .unwrap();

    let (status, response) = sync_push(&router, owner, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let receipts = response["receipts"].as_array().unwrap();
    assert_eq!(
        receipts
            .iter()
            .map(|r| r["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "applied",
            "duplicate",
            "conflict",
            "blocked",
            "applied",
            "rejected",
            "rejected"
        ]
    );
    assert_eq!(receipts[0]["version"], 1);
    assert_eq!(receipts[1]["version"], 1);
    assert_eq!(receipts[2]["code"], "SYNC_CONFLICT");
    assert_eq!(receipts[2]["current"], receipts[0]["current"]);
    assert_eq!(receipts[3]["code"], "SYNC_DEPENDENCY_FAILED");
    assert_eq!(receipts[4]["version"], 2);
    assert_eq!(receipts[4]["current"]["active"], false);
    assert_eq!(receipts[5]["code"], "TRACK_NOT_FOUND");
    assert_eq!(receipts[6]["code"], "VALIDATION_FAILED");
    let (_, retry) = sync_push(&router, owner, &batch).await;
    assert_eq!(retry["receipts"][0]["status"], "duplicate");
    assert_eq!(retry["receipts"][4]["status"], "duplicate");
    assert_eq!(retry["receipts"][2], receipts[2]);
    let mut changed = batch.clone();
    changed["operations"][0]["payload"]["active"] = json!(false);
    let (_, mismatch) = sync_push(&router, owner, &changed).await;
    assert_eq!(mismatch["receipts"][0]["code"], "IDEMPOTENCY_MISMATCH");
    assert_eq!(
        set_like(&router, owner, track, first, true, 0).await,
        (StatusCode::OK, receipts[0]["current"].clone())
    );

    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let (_, foreign) = sync_push(
        &router,
        bob,
        &json!({"operations":[like(remove,1,track,1,false)]}),
    )
    .await;
    assert_eq!(foreign["receipts"][0]["status"], "conflict");
    assert_eq!(
        foreign["receipts"][0]["current"],
        json!({"entity_id":track,"active":false,"version":0})
    );
    let feed = "/v1/sync/pull?include_likes=true";
    let (_, changes) = protected(&router, Method::GET, feed, Some(owner)).await;
    assert_eq!(changes["items"].as_array().unwrap().len(), 2);
    assert_eq!(changes["items"][0]["payload"], receipts[0]["current"]);
    assert_eq!(changes["items"][1]["payload"], receipts[4]["current"]);
    assert_eq!(
        protected(&router, Method::GET, feed, Some(bob)).await.1["items"],
        json!([])
    );
}

#[tokio::test]
async fn likes_are_private_versioned_and_retry_safe() {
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
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let owner = owner["access_token"].as_str().unwrap();
    let bob = bob["access_token"].as_str().unwrap();
    let track = Uuid::new_v4();
    let second = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1),
                        (?, 'Second', 'second', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .bind(second.to_string())
    .execute(&database)
    .await
    .unwrap();
    let set = |token, id, key, active, base| set_like(&router, token, id, key, active, base);
    let list = "/v1/me/likes";
    assert_eq!(
        protected(&router, Method::GET, list, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        set("", track, Uuid::new_v4(), true, 0).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        set(owner, Uuid::new_v4(), Uuid::new_v4(), true, 0).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        set(owner, track, Uuid::new_v4(), true, -1).await.0,
        StatusCode::BAD_REQUEST
    );

    let key = Uuid::new_v4();
    sqlx::query(
        "CREATE TRIGGER reject_like_receipt BEFORE INSERT ON like_receipts
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        set(owner, track, key, true, 0).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        protected(&router, Method::GET, list, Some(owner)).await.1["items"],
        json!([])
    );
    sqlx::query("DROP TRIGGER reject_like_receipt")
        .execute(&database)
        .await
        .unwrap();
    let first = set(owner, track, key, true, 0).await;
    assert_eq!(first.0, StatusCode::OK);
    assert_eq!(first.1["version"], 1);
    let (status, foreign) = set(bob, track, key, false, 1).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        foreign["params"]["current"],
        json!({"entity_id":track,"active":false,"version":0})
    );
    assert_eq!(set(owner, track, Uuid::new_v4(), true, 0).await, first);
    let (status, error) = set(owner, track, Uuid::new_v4(), false, 0).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "SYNC_CONFLICT");
    assert_eq!(error["params"]["current"], first.1);
    let (status, mismatch) = set(owner, track, key, false, 1).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(mismatch["code"], "IDEMPOTENCY_MISMATCH");
    assert_eq!(set(owner, second, key, true, 0).await.0, StatusCode::OK);

    let (_, page) = protected(&router, Method::GET, "/v1/me/likes?limit=1", Some(owner)).await;
    assert_eq!(page["has_more"], true);
    let next = format!("{list}?cursor={}", page["next_cursor"].as_str().unwrap());
    let (_, tail) = protected(&router, Method::GET, &next, Some(owner)).await;
    assert_ne!(page["items"][0]["entity_id"], tail["items"][0]["entity_id"]);
    assert_eq!(tail["has_more"], false);
    assert_eq!(
        protected(&router, Method::GET, &next, Some(bob)).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        protected(&router, Method::GET, list, Some(bob)).await.1["items"],
        json!([])
    );

    let removed = set(owner, track, Uuid::new_v4(), false, 1).await;
    assert_eq!(removed.1["version"], 2);
    assert_eq!(removed.1["active"], false);
    assert_eq!(set(owner, track, key, true, 0).await, first);
    assert_eq!(
        set(owner, track, Uuid::new_v4(), true, 0).await.1["params"]["current"],
        removed.1
    );
    assert_eq!(
        protected(&router, Method::GET, list, Some(owner)).await.1["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (_, legacy) = protected(&router, Method::GET, "/v1/sync/pull", Some(owner)).await;
    assert_eq!(legacy["items"], json!([]));
    let feed = "/v1/sync/pull?include_likes=true";
    let (_, changes) = protected(&router, Method::GET, feed, Some(owner)).await;
    assert_eq!(changes["items"].as_array().unwrap().len(), 3);
    assert_eq!(changes["items"][2]["payload"], removed.1);
    assert_eq!(
        protected(&router, Method::GET, feed, Some(bob)).await.1["items"],
        json!([])
    );
    let wrong_scope = format!("{feed}&cursor={}", legacy["next_cursor"].as_str().unwrap());
    assert_eq!(
        protected(&router, Method::GET, &wrong_scope, Some(owner))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}
