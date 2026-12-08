use axum::http::Method;
use axum::http::StatusCode;
use meowwave_server::auth::auth_router;
use meowwave_server::open_database;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;
use uuid::Uuid;

use super::support::{
    login, patch_preferences, protected, setup, sync_push, PASSWORD, PREFERENCES,
};

#[tokio::test]
async fn sync_preferences_replay_the_original_receipt_and_publish_only_to_the_owner() {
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
    let (_, other_device) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let other_device = other_device["access_token"].as_str().unwrap();
    let bob_id = Uuid::new_v4();
    sqlx::query("INSERT INTO users SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(bob_id.to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let operation = json!({
        "op_id":Uuid::new_v4(), "kind":"preferences", "entity_id":owner["user"]["id"],
        "local_seq":1, "payload":{"timezone":"Asia/Omsk"}
    });
    let batch = json!({"operations":[operation]});
    let (status, first) = sync_push(&router, token, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let first = &first["receipts"][0];
    assert_eq!(first["status"], "applied");
    assert_eq!(first["version"], 2);
    assert_eq!(first["current"]["timezone"], "Asia/Omsk");
    assert_eq!(
        patch_preferences(
            &router,
            other_device,
            Some(Uuid::new_v4()),
            &json!({"version":2,"timezone":"America/New_York"})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, replay) = sync_push(&router, token, &batch).await;
    assert_eq!(replay["receipts"][0]["status"], "duplicate");
    assert_eq!(replay["receipts"][0]["current"], first["current"]);
    let mut changed = batch.clone();
    changed["operations"][0]["payload"]["timezone"] = json!("UTC");
    let (_, mismatch) = sync_push(&router, token, &changed).await;
    assert_eq!(mismatch["receipts"][0]["code"], "IDEMPOTENCY_MISMATCH");

    let mut next = operation.clone();
    next["op_id"] = json!(Uuid::new_v4());
    next["local_seq"] = json!(2);
    next["base_version"] = json!(2);
    let (_, stale) = sync_push(&router, token, &json!({"operations":[next]})).await;
    let receipt = &stale["receipts"][0];
    assert_eq!(receipt["status"], "conflict");
    assert_eq!(receipt["code"], "SYNC_CONFLICT");
    assert_eq!(receipt["version"], 3);
    assert_eq!(receipt["current"]["timezone"], "America/New_York");
    next["op_id"] = json!(Uuid::new_v4());
    next["payload"]["timezone"] = json!("America/New_York");
    next["base_version"] = json!(3);
    let (_, duplicate) = sync_push(&router, token, &json!({"operations":[next]})).await;
    assert_eq!(duplicate["receipts"][0]["status"], "duplicate");
    assert_eq!(duplicate["receipts"][0]["version"], 3);

    for (entity, payload) in [
        (json!(bob_id), json!({"timezone":"UTC"})),
        (
            owner["user"]["id"].clone(),
            json!({"privacy":{"history_visibility":"public"}}),
        ),
        (owner["user"]["id"].clone(), json!({"version":3})),
    ] {
        next["op_id"] = json!(Uuid::new_v4());
        next["entity_id"] = entity;
        next["payload"] = payload;
        let (_, invalid) = sync_push(&router, token, &json!({"operations":[next]})).await;
        assert_eq!(invalid["receipts"][0]["code"], "VALIDATION_FAILED");
        assert!(invalid["receipts"][0].get("current").is_none());
    }

    let (_, legacy) = protected(&router, Method::GET, "/v1/sync/pull", Some(other_device)).await;
    assert_eq!(legacy["items"], json!([]));
    let path = "/v1/sync/pull?include_preferences=true";
    let wrong_cursor = format!("{path}&cursor={}", legacy["next_cursor"].as_str().unwrap());
    assert_eq!(
        protected(&router, Method::GET, &wrong_cursor, Some(other_device))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (_, changes) = protected(&router, Method::GET, path, Some(other_device)).await;
    let items = changes["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["kind"], "preferences");
    assert_eq!(items[0]["entity_id"], owner["user"]["id"]);
    assert_eq!(items[0]["payload"], first["current"]);
    assert_eq!(items[1]["payload"], receipt["current"]);
    let (_, foreign) = protected(&router, Method::GET, path, Some(bob)).await;
    assert_eq!(foreign["items"], json!([]));
}

#[tokio::test]
async fn sync_preferences_retries_an_old_unsupported_receipt_and_rolls_back_on_failure() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str().unwrap();
    let op_id = Uuid::new_v4();
    let user = owner["user"]["id"].as_str().unwrap();
    let op = json!({"op_id":op_id,"local_seq":1,"kind":"preferences",
        "entity_id":user,"base_version":1,"depends_on":[],"payload":{"timezone":"Asia/Omsk"}});
    let encoded = format!(
        "{{\"op_id\":\"{op_id}\",\"local_seq\":1,\"kind\":\"preferences\",\"entity_id\":\"{user}\",\"base_version\":1,\"depends_on\":[],\"payload\":{{\"timezone\":\"Asia/Omsk\"}}}}"
    );
    sqlx::query(
        "INSERT INTO operation_receipts (user_id, device_id, op_id, local_seq, digest, result, succeeded, created_at)
         VALUES (?, ?, ?, 1, ?, ?, 0, 0)",
    )
    .bind(user).bind(device.to_string()).bind(op_id.to_string())
    .bind(Sha256::digest(encoded.as_bytes()).as_slice())
    .bind(json!({"op_id":op_id,"status":"rejected","code":"SYNC_OPERATION_UNSUPPORTED"}).to_string())
    .execute(&database).await.unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_sync_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'test failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    let batch = json!({"operations":[op]});
    assert_eq!(
        sync_push(&router, token, &batch).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let (_, settings) = protected(&router, Method::GET, PREFERENCES, Some(token)).await;
    assert_eq!(settings["version"], 1);
    let (_, changes) = protected(
        &router,
        Method::GET,
        "/v1/sync/pull?include_preferences=true",
        Some(token),
    )
    .await;
    assert_eq!(changes["items"], json!([]));
    sqlx::query("DROP TRIGGER reject_sync_receipt")
        .execute(&database)
        .await
        .unwrap();
    let (_, retried) = sync_push(&router, token, &batch).await;
    assert_eq!(retried["receipts"][0]["status"], "applied");
    assert_eq!(retried["receipts"][0]["current"]["timezone"], "Asia/Omsk");
}

#[tokio::test]
async fn preferences_merge_for_the_owner_and_replay_the_original_response() {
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
    sqlx::query("INSERT INTO users SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let defaults = json!({"version":1,"privacy":{"history_visibility":"private"}});
    assert_eq!(
        protected(&router, Method::GET, PREFERENCES, Some(owner)).await,
        (StatusCode::OK, defaults.clone())
    );
    assert_eq!(
        protected(&router, Method::GET, PREFERENCES, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let key = Uuid::new_v4();
    let zone = json!({"timezone":"Asia/Omsk", "version":1});
    let (status, first) = patch_preferences(&router, owner, Some(key), &zone).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        first,
        json!({"version":2,"timezone":"Asia/Omsk","privacy":defaults["privacy"]})
    );
    let (status, second) = patch_preferences(
        &router,
        owner,
        Some(Uuid::new_v4()),
        &json!({"version":2,"timezone":"America/New_York"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        second,
        json!({"version":3,"timezone":"America/New_York","privacy":defaults["privacy"]})
    );
    drop(router);
    database.close().await;
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let router = auth_router(database, &directory.path().join("test-signing-key"))
        .await
        .unwrap();
    assert_eq!(
        patch_preferences(&router, owner, Some(key), &zone).await,
        (StatusCode::OK, first)
    );
    let (status, error) = patch_preferences(
        &router,
        owner,
        Some(key),
        &json!({"version":1,"timezone":"UTC"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");
    let (status, error) = patch_preferences(&router, owner, Some(Uuid::new_v4()), &zone).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "SYNC_CONFLICT");
    assert_eq!(
        patch_preferences(
            &router,
            owner,
            Some(Uuid::new_v4()),
            &json!({"version":3,"privacy":defaults["privacy"]})
        )
        .await,
        (StatusCode::OK, second.clone())
    );
    assert_eq!(
        protected(&router, Method::GET, PREFERENCES, Some(bob)).await,
        (StatusCode::OK, defaults)
    );
    assert_eq!(
        patch_preferences(&router, bob, Some(key), &zone).await.0,
        StatusCode::OK
    );
    assert_eq!(
        protected(&router, Method::GET, PREFERENCES, Some(owner)).await,
        (StatusCode::OK, second)
    );
}

#[tokio::test]
async fn preferences_reject_invalid_patches_and_roll_back_on_receipt_failure() {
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
    for input in [
        json!({"timezone":"UTC"}),
        json!({"version":1,"user_id":"other"}),
        json!({"version":1,"timezone":null}),
        json!({"version":1,"explicit_policy":"hide"}),
        json!({"version":1,"privacy":{}}),
        json!({"version":1,"privacy":{"history_visibility":"public"}}),
        json!({"version":1,"privacy":{"history_visibility":"private","extra":false}}),
    ] {
        assert_eq!(
            patch_preferences(&router, token, Some(Uuid::new_v4()), &input)
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{input}"
        );
    }

    let patch = json!({"version":1,"timezone":"UTC"});
    assert_eq!(
        patch_preferences(&router, token, None, &patch).await.0,
        StatusCode::BAD_REQUEST
    );
    sqlx::query(
        "CREATE TRIGGER reject_preference_receipt BEFORE INSERT ON preference_receipts
                 BEGIN SELECT RAISE(ABORT, 'test failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    let key = Uuid::new_v4();
    assert_eq!(
        patch_preferences(&router, token, Some(key), &patch).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let (_, current) = protected(&router, Method::GET, PREFERENCES, Some(token)).await;
    assert_eq!(
        current,
        json!({"version":1,"privacy":{"history_visibility":"private"}})
    );
    sqlx::query("DROP TRIGGER reject_preference_receipt")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        patch_preferences(&router, token, Some(key), &patch).await.0,
        StatusCode::OK
    );
}
