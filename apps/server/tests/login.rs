use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "a synthetic account password";

const PREFERENCES: &str = "/v1/me/preferences";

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

async fn patch_preferences(
    router: &Router,
    token: &str,
    key: Option<Uuid>,
    patch: &Value,
) -> (StatusCode, Value) {
    let mut request = Request::patch(PREFERENCES)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(key) = key {
        request = request.header("Idempotency-Key", key.to_string());
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(patch.to_string())).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let status = response.status();
    let body = to_bytes(response.into_body(), 8192).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn taste_snapshot_survives_restart_and_refreshes_atomically_for_credit_changes() {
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
    let user = owner["user"]["id"].as_str().unwrap();
    let (recording, artist) = (Uuid::new_v4(), Uuid::new_v4());
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO artists (id,name,sort_key,created_at) VALUES (?, 'Artist', 'artist', 0)",
    )
    .bind(artist.to_string())
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO recording_credits VALUES (?, 1, ?, 'credited')")
        .bind(recording.to_string())
        .bind(artist.to_string())
        .execute(&database)
        .await
        .unwrap();
    let like = json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":1,"kind":"like",
        "entity_id":recording,"base_version":0,"payload":{"active":true}}]});
    let (_, liked) = sync_push(&router, token, &like).await;
    assert_eq!(liked["receipts"][0]["status"], "applied");
    let url = "/v1/me/taste/profile";
    let (_, first) = protected(&router, Method::GET, url, Some(token)).await;
    assert_eq!(first["version"], 1);
    assert_eq!(first["source_watermark"], 1);
    assert_eq!(first["short"]["artists"][0]["id"], json!(artist));
    drop(router);
    database.close().await;
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let router = auth_router(database.clone(), &directory.path().join("test-signing-key"))
        .await
        .unwrap();
    let (_, reopened) = protected(&router, Method::GET, url, Some(token)).await;
    assert_eq!(reopened, first);
    let (_, replay) = sync_push(&router, token, &like).await;
    assert_eq!(replay["receipts"][0]["status"], "duplicate");
    let (_, unchanged) = protected(&router, Method::GET, url, Some(token)).await;
    assert_eq!(unchanged, first);

    sqlx::query("UPDATE recording_credits SET role = 'featured' WHERE recording_id = ?")
        .bind(recording.to_string())
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_taste_snapshot BEFORE UPDATE ON taste_profiles
                 BEGIN SELECT RAISE(ABORT, 'fixture'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        protected(&router, Method::GET, url, Some(token)).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let saved: (i64, i64) =
        sqlx::query_as("SELECT version, source_watermark FROM taste_profiles WHERE user_id = ?")
            .bind(user)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(saved, (1, 1));
    sqlx::query("DROP TRIGGER reject_taste_snapshot")
        .execute(&database)
        .await
        .unwrap();
    let (_, refreshed) = protected(&router, Method::GET, url, Some(token)).await;
    assert_eq!(refreshed["version"], 2);
    assert_eq!(refreshed["source_watermark"], 1);
    assert_eq!(refreshed["short"]["artists"], json!([]));
    assert_eq!(
        refreshed["short"]["recordings"],
        first["short"]["recordings"]
    );
}

#[tokio::test]
async fn taste_profile_decays_caps_and_removes_explicit_signals() {
    use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};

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
    let path = "/v1/me/taste/profile";
    let empty = |body: &Value| {
        assert_eq!(body["short"], json!({"recordings":[],"artists":[]}));
        assert_eq!(body["long"], json!({"recordings":[],"artists":[]}));
    };
    let (status, cold) = protected(&router, Method::GET, path, Some(token)).await;
    assert_eq!(status, StatusCode::OK);
    empty(&cold);
    assert_eq!(
        protected(&router, Method::GET, path, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let [fresh, aged, distant, skipped, liked, first_artist, second_artist] =
        std::array::from_fn(|_| Uuid::new_v4());
    for recording in [fresh, aged, distant, skipped, liked] {
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                     VALUES (?, 'Track', 'track', 'original', 0, 1)",
        )
        .bind(recording.to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    for artist in [first_artist, second_artist] {
        sqlx::query(
            "INSERT INTO artists (id,name,sort_key,created_at) VALUES (?, 'Artist', 'artist', 0)",
        )
        .bind(artist.to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    for (recording, position, artist, role) in [
        (fresh, 1, first_artist, "credited"),
        (fresh, 2, second_artist, "credited"),
        (fresh, 3, second_artist, "credited"),
        (aged, 1, first_artist, "credited"),
    ] {
        sqlx::query("INSERT INTO recording_credits VALUES (?, ?, ?, ?)")
            .bind(recording.to_string())
            .bind(position)
            .bind(artist.to_string())
            .bind(role)
            .execute(&database)
            .await
            .unwrap();
    }
    let now = OffsetDateTime::now_utc() - Duration::minutes(1);
    let mut operations = Vec::new();
    for (recording, age, count, kind, played_ms) in [
        (fresh, 0, 20, "finish", 60_000),
        (aged, 14, 3, "finish", 60_000),
        (distant, 100, 1, "finish", 60_000),
        (skipped, 0, 3, "skip", 1_000),
    ] {
        let wall = (now - Duration::days(age)).format(&Rfc3339).unwrap();
        for _ in 0..count {
            let id = Uuid::new_v4();
            operations.push(json!({"op_id":id,"local_seq":operations.len()+1,"kind":"listening_event","entity_id":id,
                "payload":{"event_id":id,"attempt_id":Uuid::new_v4(),"recording_id":recording,"seq":1,
                    "kind":kind,"occurred_at":wall,"played_ms":played_ms,"position_ms":played_ms,
                    "duration_ms":60_000,"ranges":[{"start_ms":0,"end_ms":played_ms}],"speed":1,
                    "context":{"kind":"track"},"replay_of":(kind == "finish").then(Uuid::new_v4)}}));
        }
    }
    let (_, pushed) = sync_push(&router, token, &json!({"operations":operations})).await;
    assert!(pushed["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .all(|receipt| receipt["status"] == "applied"));
    let find = |body: &Value, window: &str, dimension: &str, key: Uuid| {
        body[window][dimension]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == json!(key))
            .cloned()
    };
    let close = |value: &Value, expected: f64| {
        let actual = value.as_f64().unwrap();
        assert!((actual - expected).abs() < 1e-10, "{actual} != {expected}");
    };
    let (_, profile) = protected(&router, Method::GET, path, Some(token)).await;
    close(
        &find(&profile, "short", "recordings", fresh).unwrap()["weight"],
        2.0 / 3.0,
    );
    close(
        &find(&profile, "short", "artists", first_artist).unwrap()["weight"],
        2.0 / 3.0,
    );
    close(
        &find(&profile, "short", "artists", second_artist).unwrap()["weight"],
        1.0 / 3.0,
    );
    assert!(find(&profile, "short", "recordings", distant).is_none());
    assert!(find(&profile, "long", "recordings", distant).is_some());
    let fresh_long = find(&profile, "long", "recordings", fresh).unwrap();
    let aged_long = find(&profile, "long", "recordings", aged).unwrap();
    close(
        &json!(fresh_long["weight"].as_f64().unwrap() / aged_long["weight"].as_f64().unwrap()),
        2_f64.powf(14.0 / 90.0),
    );
    let skip = find(&profile, "short", "recordings", skipped).unwrap();
    close(&skip["weight"], 0.0);
    let calculated_at =
        OffsetDateTime::parse(profile["calculated_at"].as_str().unwrap(), &Rfc3339).unwrap();
    let age = (calculated_at.date() - now.date()).whole_days() as f64;
    let decay = 2_f64.powf(-age / 14.0);
    close(&skip["negative"], 1.0 - (-2.0 * decay / 3.0).exp());

    for (active, version) in [(true, 0), (false, 1)] {
        let (_, pushed) = sync_push(
            &router,
            token,
            &json!({"operations":[
                {"op_id":Uuid::new_v4(),"local_seq":1,"kind":"like","entity_id":liked,
                 "base_version":version,"payload":{"active":active}}
            ]}),
        )
        .await;
        assert_eq!(pushed["receipts"][0]["status"], "applied");
        let (_, profile) = protected(&router, Method::GET, path, Some(token)).await;
        assert_eq!(
            find(&profile, "short", "recordings", liked).is_some(),
            active
        );
    }

    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, foreign) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let (_, profile) =
        protected(&router, Method::GET, path, foreign["access_token"].as_str()).await;
    empty(&profile);
}

#[tokio::test]
async fn listening_stats_distinguishes_launch_contexts_and_reattributes_late_starts() {
    use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};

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
    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, foreign) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let foreign = foreign["access_token"].as_str().unwrap();
    let [recording, first_attempt, second_attempt, third_attempt, first_list, second_list] =
        std::array::from_fn(|_| Uuid::new_v4());
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();

    let now = OffsetDateTime::now_utc() - Duration::days(1);
    let event = |attempt, seq, kind, occurred_at: OffsetDateTime, played_ms, context| {
        let id = Uuid::new_v4();
        let ranges = if played_ms == 0 {
            json!([])
        } else {
            json!([{"start_ms":0,"end_ms":played_ms}])
        };
        json!({"operations":[{"op_id":id,"local_seq":1,"kind":"listening_event","entity_id":id,
            "payload":{"event_id":id,"attempt_id":attempt,"recording_id":recording,"seq":seq,
                "kind":kind,"occurred_at":occurred_at.format(&Rfc3339).unwrap(),
                "played_ms":played_ms,"position_ms":played_ms,"ranges":ranges,
                "duration_ms":if attempt == first_attempt {30_000} else {60_000},"speed":1,"context":context}}]})
    };
    for body in [
        event(
            first_attempt,
            2,
            "finish",
            now,
            15_000,
            json!({"kind":"playlist","id":first_list}),
        ),
        event(
            second_attempt,
            1,
            "skip",
            now,
            10_000,
            json!({"kind":"playlist","id":second_list}),
        ),
        event(
            third_attempt,
            1,
            "finish",
            now,
            2_000,
            json!({"kind":"track"}),
        ),
    ] {
        let (_, pushed) = sync_push(&router, owner, &body).await;
        assert_eq!(pushed["receipts"][0]["status"], "applied");
    }

    let path = "/v1/me/listening/stats";
    let by_context = format!("{path}?days=7&dimension=context");
    let first_key = format!("playlist/{first_list}");
    let second_key = format!("playlist/{second_list}");
    let (status, page) = protected(&router, Method::GET, &by_context, Some(owner)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        page,
        json!({"items":[
        {"dimension":"context","key":first_key,"listened_ms":15_000,"qualified":1,"full":0,"quick_skips":0,"repeats":0},
        {"dimension":"context","key":second_key,"listened_ms":10_000,"qualified":0,"full":0,"quick_skips":1,"repeats":0},
        {"dimension":"context","key":"track","listened_ms":2_000,"qualified":0,"full":0,"quick_skips":0,"repeats":0}
    ],"has_more":false})
    );
    let (_, head) = protected(
        &router,
        Method::GET,
        &format!("{by_context}&limit=1"),
        Some(owner),
    )
    .await;
    let cursor = head["next_cursor"].as_str().unwrap();
    let next = format!("{by_context}&cursor={cursor}");
    let (_, foreign_page) = protected(&router, Method::GET, &by_context, Some(foreign)).await;
    assert_eq!(foreign_page, json!({"items":[],"has_more":false}));
    assert_eq!(
        protected(&router, Method::GET, &next, Some(foreign))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (_, tail) = protected(&router, Method::GET, &next, Some(owner)).await;
    assert_eq!(
        tail["items"],
        json!(&page["items"].as_array().unwrap()[1..])
    );
    let (_, all_time) = protected(
        &router,
        Method::GET,
        &format!("{path}?dimension=context"),
        Some(owner),
    )
    .await;
    assert_eq!(all_time, page);
    let (_, before) = protected(&router, Method::GET, &format!("{path}?days=7"), Some(owner)).await;
    let mut late = event(
        first_attempt,
        1,
        "start",
        now - Duration::seconds(20),
        0,
        json!({"kind":"playlist","id":second_list}),
    );
    late["operations"][0]["payload"]["replay_of"] = json!(Uuid::new_v4());
    let (_, pushed) = sync_push(&router, owner, &late).await;
    assert_eq!(pushed["receipts"][0]["status"], "applied");
    assert_eq!(
        protected(&router, Method::GET, &next, Some(owner)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (_, refreshed) = protected(&router, Method::GET, &by_context, Some(owner)).await;
    assert_eq!(refreshed["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        refreshed["items"][0],
        json!({"dimension":"context","key":second_key,
        "listened_ms":25_000,"qualified":1,"full":0,"quick_skips":1,"repeats":1})
    );
    let (_, after) = protected(&router, Method::GET, &format!("{path}?days=7"), Some(owner)).await;
    assert_eq!(before["items"][0]["listened_ms"], 27_000);
    assert_eq!(after["items"][0]["listened_ms"], 27_000);
}

#[tokio::test]
async fn listening_stats_credits_each_artist_once_without_changing_recording_totals() {
    use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};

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
    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, foreign) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let foreign = foreign["access_token"].as_str().unwrap();
    let [first_artist, second_artist, replacement, duet, solo, uncredited] =
        std::array::from_fn(|_| Uuid::new_v4());
    for (artist, name) in [
        (first_artist, "First"),
        (second_artist, "Second"),
        (replacement, "Replacement"),
    ] {
        sqlx::query("INSERT INTO artists (id,name,sort_key,created_at) VALUES (?, ?, ?, 0)")
            .bind(artist.to_string())
            .bind(name)
            .bind(name)
            .execute(&database)
            .await
            .unwrap();
    }
    let occurred_at = (OffsetDateTime::now_utc() - Duration::days(1))
        .format(&Rfc3339)
        .unwrap();
    for (recording, kind, played_ms) in [
        (duet, "finish", 50_000),
        (solo, "skip", 3_000),
        (uncredited, "finish", 8_000),
    ] {
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                     VALUES (?, 'Track', 'track', 'original', 0, 1)",
        )
        .bind(recording.to_string())
        .execute(&database)
        .await
        .unwrap();
        let id = Uuid::new_v4();
        let (_, pushed) = sync_push(&router, owner, &json!({"operations":[
            {"op_id":id,"local_seq":1,"kind":"listening_event","entity_id":id,
             "payload":{"event_id":id,"attempt_id":Uuid::new_v4(),"recording_id":recording,"seq":1,
                "kind":kind,"occurred_at":occurred_at,"played_ms":played_ms,"position_ms":played_ms,
                "duration_ms":60_000,"ranges":[{"start_ms":0,"end_ms":played_ms}],
                "speed":1,"context":{"kind":"track"},"replay_of":(recording == duet).then(Uuid::new_v4)}}]
        })).await;
        assert_eq!(pushed["receipts"][0]["status"], "applied");
    }
    for (recording, position, artist, role) in [
        (duet, 1, first_artist, "credited"),
        (duet, 2, second_artist, "credited"),
        (duet, 3, first_artist, "featured"),
        (solo, 1, first_artist, "credited"),
    ] {
        sqlx::query("INSERT INTO recording_credits VALUES (?, ?, ?, ?)")
            .bind(recording.to_string())
            .bind(position)
            .bind(artist.to_string())
            .bind(role)
            .execute(&database)
            .await
            .unwrap();
    }

    let path = "/v1/me/listening/stats";
    let artist_page = format!("{path}?days=7&dimension=artist");
    let (status, page) = protected(&router, Method::GET, &artist_page, Some(owner)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        page,
        json!({"items":[
        {"dimension":"artist","key":first_artist,"listened_ms":53_000,"qualified":1,"full":1,"quick_skips":1,"repeats":1},
        {"dimension":"artist","key":second_artist,"listened_ms":50_000,"qualified":1,"full":1,"quick_skips":0,"repeats":1}
    ],"has_more":false})
    );
    let recording_page = format!("{path}?days=7");
    let (_, recordings) = protected(&router, Method::GET, &recording_page, Some(owner)).await;
    let total: i64 = recordings["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["listened_ms"].as_i64().unwrap())
        .sum();
    assert_eq!(total, 61_000);

    let (_, first_artists) = protected(
        &router,
        Method::GET,
        &format!("{artist_page}&limit=1"),
        Some(owner),
    )
    .await;
    let cursor = first_artists["next_cursor"].as_str().unwrap();
    let next_artist = format!("{artist_page}&cursor={cursor}");
    let (_, foreign_page) = protected(&router, Method::GET, &artist_page, Some(foreign)).await;
    assert_eq!(foreign_page, json!({"items":[],"has_more":false}));
    assert_eq!(
        protected(&router, Method::GET, &next_artist, Some(foreign))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (_, artists_tail) = protected(&router, Method::GET, &next_artist, Some(owner)).await;
    assert_eq!(artists_tail["items"], json!([page["items"][1].clone()]));
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{recording_page}&cursor={cursor}"),
            Some(owner)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, first_recordings) = protected(
        &router,
        Method::GET,
        &format!("{recording_page}&limit=1"),
        Some(owner),
    )
    .await;
    let recording_cursor = first_recordings["next_cursor"].as_str().unwrap();

    sqlx::query(
        "UPDATE recording_credits SET artist_id = ? WHERE recording_id = ? AND position = 2",
    )
    .bind(replacement.to_string())
    .bind(duet.to_string())
    .execute(&database)
    .await
    .unwrap();
    let (status, stale) = protected(&router, Method::GET, &next_artist, Some(owner)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(stale["code"], "VALIDATION_FAILED");
    let (_, refreshed) = protected(&router, Method::GET, &artist_page, Some(owner)).await;
    assert_eq!(refreshed["items"][1]["key"], json!(replacement));
    let (status, recordings_tail) = protected(
        &router,
        Method::GET,
        &format!("{recording_page}&cursor={recording_cursor}"),
        Some(owner),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        recordings_tail["items"],
        json!(&recordings["items"].as_array().unwrap()[1..])
    );
}

#[tokio::test]
async fn listening_stats_page_private_recordings_for_the_selected_window() {
    use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};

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
    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, foreign) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let foreign = foreign["access_token"].as_str().unwrap();

    let [left, right, quarter, archived, future] = std::array::from_fn(|_| Uuid::new_v4());
    let (recent, month) = (left.min(right), left.max(right));
    let time = OffsetDateTime::now_utc();
    let event = |recording, days_ago, played_ms| {
        let id = Uuid::new_v4();
        let occurred_at = (time - Duration::days(days_ago)).format(&Rfc3339).unwrap();
        json!({"operations":[{"op_id":id,"local_seq":1,"kind":"listening_event","entity_id":id,
            "payload":{"event_id":id,"attempt_id":Uuid::new_v4(),"recording_id":recording,"seq":1,
                "kind":"finish","occurred_at":occurred_at,"played_ms":played_ms,"position_ms":played_ms,
                "ranges":[{"start_ms":0,"end_ms":played_ms}],"speed":1,"context":{"kind":"track"}}}]})
    };
    for (recording, days, played) in [
        (recent, 1, 5_000),
        (month, 10, 5_000),
        (quarter, 40, 3_000),
        (archived, 100, 2_000),
        (future, -1, 6_000),
    ] {
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                     VALUES (?, 'Track', 'track', 'original', 0, 1)",
        )
        .bind(recording.to_string())
        .execute(&database)
        .await
        .unwrap();
        let (_, pushed) = sync_push(&router, owner, &event(recording, days, played)).await;
        assert_eq!(pushed["receipts"][0]["status"], "applied");
    }

    let path = "/v1/me/listening/stats";
    assert_eq!(
        protected(&router, Method::GET, path, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    for (query, expected) in [
        ("days=7", vec![recent]),
        ("days=30", vec![recent, month]),
        ("days=90", vec![recent, month, quarter]),
        (
            "dimension=recording",
            vec![recent, month, quarter, archived],
        ),
    ] {
        let (status, page) = protected(
            &router,
            Method::GET,
            &format!("{path}?{query}"),
            Some(owner),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let keys: Vec<_> = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["key"].clone())
            .collect();
        assert_eq!(
            keys,
            expected.into_iter().map(|id| json!(id)).collect::<Vec<_>>()
        );
        assert_eq!(
            page["items"][0],
            json!({"dimension":"recording","key":recent,"listened_ms":5000,
            "qualified":0,"full":0,"quick_skips":0,"repeats":0})
        );
    }
    for query in ["days=8", "dimension=genre", "limit=0", "limit=251"] {
        assert_eq!(
            protected(
                &router,
                Method::GET,
                &format!("{path}?{query}"),
                Some(owner)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }

    let (_, first) = protected(
        &router,
        Method::GET,
        &format!("{path}?days=30&limit=1"),
        Some(owner),
    )
    .await;
    assert_eq!(first["has_more"], true);
    let cursor = first["next_cursor"].as_str().unwrap();
    let next = format!("{path}?days=30&cursor={cursor}");
    for (token, url) in [
        (foreign, next.clone()),
        (owner, format!("{path}?days=7&cursor={cursor}")),
    ] {
        let (status, response) = protected(&router, Method::GET, &url, Some(token)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(response["code"], "VALIDATION_FAILED");
    }
    let (_, empty) = protected(&router, Method::GET, path, Some(foreign)).await;
    assert_eq!(empty, json!({"items":[],"has_more":false}));
    let (_, foreign_push) = sync_push(&router, foreign, &event(month, 1, 9_000)).await;
    assert_eq!(foreign_push["receipts"][0]["status"], "applied");
    let (status, tail) = protected(&router, Method::GET, &next, Some(owner)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(tail["items"][0]["key"], json!(month));
    assert_eq!(tail["items"][0]["listened_ms"], 5_000);
    assert_eq!(tail["has_more"], false);
    assert!(tail.get("next_cursor").is_none());
    let (_, new_event) = sync_push(&router, owner, &event(month, 1, 1_000)).await;
    assert_eq!(new_event["receipts"][0]["status"], "applied");
    let (status, stale) = protected(&router, Method::GET, &next, Some(owner)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(stale["code"], "VALIDATION_FAILED");
}

#[tokio::test]
async fn listening_daily_redistributes_late_intervals_across_utc_midnight() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str().unwrap();
    let user = owner["user"]["id"].as_str().unwrap();
    let [recording, attempt, replay_of] = std::array::from_fn(|_| Uuid::new_v4());
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();

    let event = |local_seq, seq, kind, occurred_at, played_ms| {
        let id = Uuid::new_v4();
        let ranges = if played_ms == 0 {
            json!([])
        } else {
            json!([{"start_ms":0,"end_ms":played_ms}])
        };
        json!({"op_id":id,"local_seq":local_seq,"kind":"listening_event","entity_id":id,
            "payload":{"event_id":id,"attempt_id":attempt,"recording_id":recording,"seq":seq,
                "kind":kind,"occurred_at":occurred_at,"played_ms":played_ms,"position_ms":played_ms,
                "duration_ms":60_000,"ranges":ranges,"speed":1,"context":{"kind":"track"}}})
    };
    let finish = event(1, 3, "finish", "2026-01-02T00:00:30Z", 30_000);
    let (_, response) = sync_push(&router, token, &json!({"operations":[finish.clone()]})).await;
    assert_eq!(response["receipts"][0]["status"], "applied");
    let daily = || {
        sqlx::query_as::<_, (String, i64, i64, i64)>(
            "SELECT day,listened_ms,qualified,repeats FROM listening_daily
             WHERE user_id = ? AND dimension = 'recording' AND bucket = ? ORDER BY day",
        )
        .bind(user)
        .bind(recording.to_string())
        .fetch_all(&database)
    };
    assert_eq!(
        daily().await.unwrap(),
        [("2026-01-02".to_owned(), 30_000, 1, 0)]
    );

    let checkpoint = event(2, 2, "checkpoint", "2026-01-02T00:00:10Z", 20_000);
    let mut start = event(3, 1, "start", "2026-01-01T23:59:50Z", 0);
    start["payload"]["replay_of"] = json!(replay_of);
    let mut duplicate = finish;
    duplicate["op_id"] = json!(Uuid::new_v4());
    duplicate["local_seq"] = json!(4);
    let (_, response) = sync_push(
        &router,
        token,
        &json!({"operations":[checkpoint,start,duplicate]}),
    )
    .await;
    let statuses: Vec<_> = response["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|receipt| receipt["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["applied", "applied", "duplicate"]);
    assert_eq!(
        daily().await.unwrap(),
        [
            ("2026-01-01".to_owned(), 10_000, 1, 1),
            ("2026-01-02".to_owned(), 20_000, 0, 0),
        ]
    );
    let intervals: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT seq, started_at, ended_at FROM listening_intervals
         WHERE user_id = ? ORDER BY seq",
    )
    .bind(user)
    .fetch_all(&database)
    .await
    .unwrap();
    let midnight = 1_767_312_000_000_i64;
    assert_eq!(
        intervals,
        [
            (1, midnight - 10_000, midnight - 10_000),
            (2, midnight - 10_000, midnight + 10_000),
            (3, midnight + 20_000, midnight + 30_000),
        ]
    );
    // Каждое затронутое сутки помечаются грязными: их заново пересчитывает
    // задача listening_aggregate (docs/SCHEDULER.md).
    let dirty: Vec<String> =
        sqlx::query_scalar("SELECT day FROM listening_dirty_days WHERE user_id = ? ORDER BY day")
            .bind(user)
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(dirty, ["2026-01-01".to_owned(), "2026-01-02".to_owned()]);
}

#[tokio::test]
async fn listening_history_pages_attempts_owned_by_the_authenticated_account() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let [first_device, second_device, foreign_user] = std::array::from_fn(|_| Uuid::new_v4());
    let (_, first) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        first_device,
    )
    .await;
    let (_, second) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        second_device,
    )
    .await;
    let first = first["access_token"].as_str().unwrap();
    let second = second["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(foreign_user.to_string()).execute(&database).await.unwrap();
    let (_, foreign) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let foreign = foreign["access_token"].as_str().unwrap();
    let [recording, attempt, older] = std::array::from_fn(|_| Uuid::new_v4());
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    let event = |attempt, seq, seconds, kind, played_ms| {
        let id = Uuid::new_v4();
        json!({"operations":[{"op_id":id,"local_seq":1,"entity_id":id,"kind":"listening_event",
            "payload":{"event_id":id,"attempt_id":attempt,"recording_id":recording,"seq":seq,
                "kind":kind,"occurred_at":format!("2026-01-01T00:00:{seconds:02}Z"),"played_ms":played_ms,
                "position_ms":0,"ranges":[],"speed":1,"context":{"kind":"track"}}}]})
    };
    let mut skipped = event(older, 1, 10, "skip", 1_000);
    skipped["operations"][0]["payload"]["duration_ms"] = json!(10_000);
    skipped["operations"][0]["payload"]["ranges"] = json!([{"start_ms":0,"end_ms":1000}]);
    for (token, body) in [
        (first, event(attempt, 2, 20, "checkpoint", 500)),
        (second, event(attempt, 1, 20, "start", 0)),
        (first, skipped),
    ] {
        let (_, pushed) = sync_push(&router, token, &body).await;
        assert_eq!(pushed["receipts"][0]["status"], "applied");
    }

    let path = "/v1/me/listening/history";
    assert_eq!(
        protected(&router, Method::GET, path, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("{path}?limit=1"),
        Some(first),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], true);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["id"], json!(attempt));
    assert_eq!(
        page["items"][0]["device_id"],
        json!(first_device.max(second_device))
    );
    assert_eq!(page["items"][0]["started_at"], "2026-01-01T00:00:20Z");
    assert_eq!(page["items"][0]["context"], json!({"kind":"track"}));
    assert_eq!(page["items"][0].get("coverage"), Some(&Value::Null));
    assert!(page["items"][0].get("ended_at").is_none());
    assert!(page["items"][0].get("user_id").is_none());

    let cursor = page["next_cursor"].as_str().unwrap();
    let next = format!("{path}?limit=2&cursor={cursor}");
    let (status, rejected) = protected(&router, Method::GET, &next, Some(foreign)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(rejected["code"], "VALIDATION_FAILED");
    let (_, empty) = protected(&router, Method::GET, path, Some(foreign)).await;
    assert_eq!(empty, json!({"items":[],"has_more":false}));
    let foreign_attempt = Uuid::new_v4();
    let (_, pushed) = sync_push(&router, foreign, &event(foreign_attempt, 1, 30, "start", 0)).await;
    assert_eq!(pushed["receipts"][0]["status"], "applied");
    let (_, foreign_page) = protected(&router, Method::GET, path, Some(foreign)).await;
    assert_eq!(foreign_page["items"].as_array().unwrap().len(), 1);
    assert_eq!(foreign_page["items"][0]["id"], json!(foreign_attempt));
    for query in ["limit=0", "limit=251", "cursor=invalid"] {
        let (status, _) = protected(
            &router,
            Method::GET,
            &format!("{path}?{query}"),
            Some(first),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    let (_, checkpoint) =
        sync_push(&router, second, &event(attempt, 2, 21, "checkpoint", 1_000)).await;
    assert_eq!(checkpoint["receipts"][0]["status"], "applied");
    let (status, tail) = protected(&router, Method::GET, &next, Some(second)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(tail["has_more"], false);
    assert!(tail.get("next_cursor").is_none());
    let items = tail["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], json!(attempt));
    assert_eq!(
        items[0]["device_id"],
        json!(first_device.min(second_device))
    );
    assert_eq!(items[1]["id"], json!(older));
    assert_eq!(items[1]["ended_at"], "2026-01-01T00:00:10Z");
    assert_eq!(items[1]["quick_skip"], true);
    assert_eq!(items[1]["coverage"], 0.1);
    assert_eq!(items[1]["unique_ms"], 1_000);

    let (_, late) = sync_push(&router, first, &event(attempt, 1, 5, "start", 0)).await;
    assert_eq!(late["receipts"][0]["status"], "applied");
    let (status, stale) = protected(&router, Method::GET, &next, Some(first)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(stale["code"], "VALIDATION_FAILED");
    let (_, refreshed) = protected(&router, Method::GET, path, Some(first)).await;
    assert_eq!(refreshed["items"][2]["device_id"], json!(first_device));
    assert_eq!(refreshed["items"][2]["started_at"], "2026-01-01T00:00:05Z");
}

#[tokio::test]
async fn listening_attempt_converges_after_seek_replay_and_late_events() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str().unwrap();
    let [recording, attempt, replay_of] = std::array::from_fn(|_| Uuid::new_v4());
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();

    let event = |local_seq, seq, kind, seconds, played_ms, ranges| {
        let event_id = Uuid::new_v4();
        json!({"op_id":event_id,"local_seq":local_seq,"kind":"listening_event","entity_id":event_id,
            "payload":{"event_id":event_id,"attempt_id":attempt,"seq":seq,"recording_id":recording,
                "kind":kind,"occurred_at":format!("2026-01-01T00:{:02}:{:02}Z",seconds / 60,seconds % 60),
                "played_ms":played_ms,"position_ms":0,"speed":1,"context":{"kind":"track"},"ranges":ranges}})
    };
    let finish = event(
        1,
        4,
        "finish",
        65,
        55_000,
        json!([{"start_ms":85_000,"end_ms":95_000}]),
    );
    let (status, response) =
        sync_push(&router, token, &json!({"operations":[finish.clone()]})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["receipts"][0]["status"], "applied");
    let read = "SELECT listened_ms, unique_ms, duration_ms, coverage, terminal, qualified, quick_skip, full
                FROM playback_attempts WHERE device_id = ? AND attempt_id = ?";
    let load = || {
        sqlx::query(read)
            .bind(device.to_string())
            .bind(attempt.to_string())
            .fetch_one(&database)
    };
    use sqlx::Row;
    let projected = load().await.unwrap();
    assert_eq!(projected.get::<i64, _>("listened_ms"), 55_000);
    assert_eq!(projected.get::<Option<f64>, _>("coverage"), None);

    let mut pause = event(
        2,
        2,
        "pause",
        30,
        30_000,
        json!([{"start_ms":0,"end_ms":30_000}]),
    );
    pause["payload"]["duration_ms"] = json!(100_000);
    let mut start = event(3, 1, "start", 0, 0, json!([]));
    start["payload"]["replay_of"] = json!(replay_of);
    start["payload"]["duration_ms"] = json!(99_000);
    let checkpoint = event(
        4,
        3,
        "checkpoint",
        55,
        45_000,
        json!([{"start_ms":10_000,"end_ms":25_000}]),
    );
    let mut duplicate = finish;
    duplicate["local_seq"] = json!(5);
    duplicate["op_id"] = json!(Uuid::new_v4());
    let (_, response) = sync_push(
        &router,
        token,
        &json!({"operations":[pause,start,checkpoint,duplicate]}),
    )
    .await;
    let receipts: Vec<_> = response["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|receipt| receipt["status"].as_str().unwrap())
        .collect();
    assert_eq!(receipts, ["applied", "applied", "applied", "duplicate"]);

    let projected = load().await.unwrap();
    assert_eq!(projected.get::<i64, _>("listened_ms"), 55_000);
    assert_eq!(projected.get::<i64, _>("unique_ms"), 40_000);
    assert_eq!(projected.get::<i64, _>("duration_ms"), 100_000);
    assert_eq!(projected.get::<f64, _>("coverage"), 0.4);
    assert_eq!(projected.get::<String, _>("terminal"), "finish");
    assert!(projected.get::<bool, _>("qualified"));
    assert!(!projected.get::<bool, _>("quick_skip"));
    assert!(!projected.get::<bool, _>("full"));
    let metadata: (String, i64, i64, String, String) = sqlx::query_as(
        "SELECT user_id, started_at, ended_at, replay_of, union_ranges FROM playback_attempts",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(metadata.0, owner["user"]["id"].as_str().unwrap());
    assert_eq!(metadata.2 - metadata.1, 65_000);
    assert_eq!(metadata.3, replay_of.to_string());
    assert_eq!(
        serde_json::from_str::<Value>(&metadata.4).unwrap(),
        json!([{"start_ms":0,"end_ms":30_000},{"start_ms":85_000,"end_ms":95_000}])
    );
    for (kind, played, expected_flags) in [
        ("skip", 10_000, (false, true, false)),
        ("error", 90_000, (true, false, false)),
        ("finish", 90_000, (true, false, true)),
    ] {
        let next_attempt = Uuid::new_v4();
        let mut operation = event(
            6,
            1,
            kind,
            100,
            played,
            json!([{"start_ms":0,"end_ms":played}]),
        );
        operation["payload"]["attempt_id"] = json!(next_attempt);
        operation["payload"]["duration_ms"] = json!(100_000);
        let (_, response) = sync_push(&router, token, &json!({"operations":[operation]})).await;
        assert_eq!(response["receipts"][0]["status"], "applied");
        let flags: (bool, bool, bool) = sqlx::query_as(
            "SELECT qualified, quick_skip, full FROM playback_attempts WHERE device_id = ? AND attempt_id = ?",
        ).bind(device.to_string()).bind(next_attempt.to_string()).fetch_one(&database).await.unwrap();
        assert_eq!(flags, expected_flags);
    }
}

#[tokio::test]
async fn sync_listening_event_is_immutable_private_and_safe_to_retry() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str().unwrap();
    let recording = Uuid::new_v4();
    let attempt = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();

    let event = |seq, kind, seconds, played| {
        let event_id = Uuid::new_v4();
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"listening_event","entity_id":event_id,
            "payload":{"event_id":event_id,"attempt_id":attempt,"seq":seq,"recording_id":recording,
                "kind":kind,"occurred_at":format!("2026-01-01T00:00:{seconds:02}Z"),"played_ms":played,
                "position_ms":played,"duration_ms":100_000,"speed":1,"context":{"kind":"track"},
                "ranges":[{"start_ms":0,"end_ms":played}]}})
    };
    let finish = event(3, "finish", 30, 30_000);
    let initial_batch = json!({"operations":[finish.clone()]});
    sqlx::query(
        "CREATE TRIGGER reject_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'fixture'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, token, &initial_batch).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let projections: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM playback_attempts), (SELECT count(*) FROM listening_intervals),
                (SELECT count(*) FROM listening_daily)",
    ).fetch_one(&database).await.unwrap();
    assert_eq!(projections, (0, 0, 0));
    sqlx::query("DROP TRIGGER reject_receipt")
        .execute(&database)
        .await
        .unwrap();
    let (status, response) = sync_push(&router, token, &initial_batch).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        response["receipts"][0],
        json!({"op_id":finish["op_id"],"status":"applied"})
    );
    let (_, replay) = sync_push(&router, token, &initial_batch).await;
    assert_eq!(replay["receipts"][0]["status"], "duplicate");
    // Keep the original operation digest while reconstructing a pre-journal receipt.
    sqlx::raw_sql(
        "DELETE FROM listening_daily;
         DELETE FROM listening_intervals;
         DELETE FROM playback_attempts;
         DELETE FROM listening_events;
         UPDATE operation_receipts SET succeeded = 0, result = json_object(
             'op_id', op_id, 'status', 'rejected', 'code', 'SYNC_OPERATION_UNSUPPORTED'
         );",
    )
    .execute(&database)
    .await
    .unwrap();
    let (_, after_upgrade) = sync_push(&router, token, &initial_batch).await;
    assert_eq!(after_upgrade["receipts"][0]["status"], "applied");
    // Removing receipts simulates a retry beyond their retention window.
    sqlx::query("DELETE FROM operation_receipts")
        .execute(&database)
        .await
        .unwrap();
    let mut same_event = finish.clone();
    same_event["op_id"] = json!(Uuid::new_v4());
    same_event["local_seq"] = json!(7);
    let (_, replay) = sync_push(&router, token, &json!({"operations":[same_event.clone()]})).await;
    assert_eq!(replay["receipts"][0]["status"], "duplicate");

    let mut changed = same_event;
    changed["op_id"] = json!(Uuid::new_v4());
    changed["payload"]["position_ms"] = json!(29_000);
    let mut late = event(2, "checkpoint", 20, 20_000);
    late["local_seq"] = json!(8);
    let mut occupied_seq = event(2, "checkpoint", 20, 20_000);
    occupied_seq["local_seq"] = json!(9);
    let mut after_finish = event(4, "checkpoint", 40, 40_000);
    after_finish["local_seq"] = json!(10);
    let (_, response) = sync_push(
        &router,
        token,
        &json!({"operations":[changed,late,occupied_seq,after_finish]}),
    )
    .await;
    let receipts = response["receipts"].as_array().unwrap();
    assert_eq!(receipts[0]["code"], "IDEMPOTENCY_MISMATCH");
    assert_eq!(receipts[1]["status"], "applied");
    assert_eq!(receipts[2]["code"], "SYNC_CONFLICT");
    assert_eq!(receipts[3]["code"], "SYNC_CONFLICT");
    assert!(receipts
        .iter()
        .all(|receipt| receipt.get("current").is_none()));

    let mut invalid_batch = Vec::new();
    for (field, invalid_value) in [
        ("user_id", json!(Uuid::new_v4())),
        ("device_id", json!(Uuid::new_v4())),
        ("seq", json!(0)),
        ("speed", json!(5)),
        ("duration_ms", json!(9_999)),
        (
            "ranges",
            json!([{"start_ms":0,"end_ms":10}, {"start_ms":5,"end_ms":20}]),
        ),
        ("occurred_at", json!("invalid timestamp")),
    ] {
        let mut invalid = event(1, "start", 10, 10_000);
        invalid["local_seq"] = json!(11 + invalid_batch.len());
        invalid["payload"][field] = invalid_value;
        invalid_batch.push(invalid);
    }
    let mut too_fast = event(1, "start", 19, 1_000);
    too_fast["local_seq"] = json!(11 + invalid_batch.len());
    invalid_batch.push(too_fast);
    let (_, response) = sync_push(&router, token, &json!({"operations":invalid_batch})).await;
    assert!(
        response["receipts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|receipt| {
                receipt["status"] == "rejected" && receipt["code"] == "VALIDATION_FAILED"
            }),
        "{response}"
    );

    let mut missing = event(1, "start", 10, 10_000);
    missing["payload"]["recording_id"] = json!(Uuid::new_v4());
    let (_, response) = sync_push(&router, token, &json!({"operations":[missing]})).await;
    assert_eq!(response["receipts"][0]["code"], "TRACK_NOT_FOUND");

    let [other_user, other_device] = std::array::from_fn(|_| Uuid::new_v4());
    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(other_user.to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, other_device).await;
    let bob = bob["access_token"].as_str().unwrap();
    let (_, response) = sync_push(&router, bob, &initial_batch).await;
    assert_eq!(response["receipts"][0]["status"], "applied");
    for token in [token, bob] {
        let (_, pull) = protected(&router, Method::GET, "/v1/sync/pull", Some(token)).await;
        assert_eq!(pull["items"], json!([]));
    }

    let saved: Vec<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT user_id,device_id,seq,json_extract(payload,'$.played_ms')
         FROM listening_events ORDER BY seq, device_id",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(saved.len(), 3);
    let owner_id = owner["user"]["id"].as_str().unwrap().to_owned();
    assert!(saved.contains(&(owner_id.clone(), device.to_string(), 2, 20_000)));
    assert!(saved.contains(&(owner_id, device.to_string(), 3, 30_000)));
    assert!(saved.contains(&(other_user.to_string(), other_device.to_string(), 3, 30_000)));
}

#[tokio::test]
async fn sync_deletes_playlist_once_and_publishes_private_tombstone() {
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
    let (_, peer) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let owner = owner["access_token"].as_str().unwrap();
    let peer = peer["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let [id, item, recording] = std::array::from_fn(|_| Uuid::new_v4());
    let input = json!({"id":id,"title":"Mix"});
    assert_eq!(
        playlist_post(&router, owner, Uuid::new_v4(), &input)
            .await
            .0,
        StatusCode::CREATED
    );
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();

    let op = |seq, kind, version, payload| {
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":kind,
               "entity_id":id,"base_version":version,"payload":payload})
    };
    let insert = json!({"operations":[op(1,"playlist_item",1,json!({"action":"insert","item_id":item,"recording_id":recording}))]});
    let (_, inserted) = sync_push(&router, owner, &insert).await;
    assert_eq!(inserted["receipts"][0]["version"], 2);
    let feed = "/v1/sync/pull";
    let (_, before) = protected(&router, Method::GET, feed, Some(peer)).await;
    let after = format!("{feed}?cursor={}", before["next_cursor"].as_str().unwrap());
    let delete = json!({"operations":[op(4,"playlist_delete",2,json!({}))]});
    let (_, foreign) = sync_push(&router, bob, &delete).await;
    assert_eq!(foreign["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
    assert!(foreign["receipts"][0].get("version").is_none());
    assert!(foreign["receipts"][0].get("current").is_none());
    let invalid = json!({"operations":[op(2,"playlist_delete",2,json!({"title":"Unexpected"})),
        op(3,"playlist_delete",1,json!({}))]});
    let (_, results) = sync_push(&router, owner, &invalid).await;
    assert_eq!(results["receipts"][0]["code"], "VALIDATION_FAILED");
    assert_eq!(results["receipts"][1]["status"], "conflict");
    assert_eq!(
        results["receipts"][1]["current"],
        inserted["receipts"][0]["current"]
    );

    sqlx::query(
        "CREATE TRIGGER reject_delete_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, owner, &delete).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let playlist = format!("/v1/me/playlists/{id}");
    assert_eq!(
        protected(&router, Method::GET, &playlist, Some(peer))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        protected(&router, Method::GET, &after, Some(peer)).await.1["items"],
        json!([])
    );
    sqlx::query("DROP TRIGGER reject_delete_receipt")
        .execute(&database)
        .await
        .unwrap();

    let (_, applied) = sync_push(&router, owner, &delete).await;
    assert_eq!(applied["receipts"][0]["status"], "applied");
    assert_eq!(applied["receipts"][0]["version"], 3);
    assert!(applied["receipts"][0].get("current").is_none());
    let (_, retry) = sync_push(&router, owner, &delete).await;
    assert_eq!(retry["receipts"][0]["status"], "duplicate");
    assert_eq!(retry["receipts"][0]["version"], 3);
    let mut changed = delete.clone();
    changed["operations"][0]["base_version"] = json!(1);
    assert_eq!(
        sync_push(&router, owner, &changed).await.1["receipts"][0]["code"],
        "IDEMPOTENCY_MISMATCH"
    );
    let subsequent = json!({"operations":[op(1,"playlist_edit",2,json!({"title":"Rename"})),
        op(2,"playlist_item",2,json!({"action":"remove","item_id":item})),
        op(3,"playlist_create",0,json!({"title":"Mix"})),
        op(4,"playlist_delete",2,json!({}))]});
    let (_, results) = sync_push(&router, peer, &subsequent).await;
    assert_eq!(results["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
    assert_eq!(results["receipts"][1]["code"], "PLAYLIST_NOT_FOUND");
    assert_eq!(results["receipts"][2]["status"], "conflict");
    assert!(results["receipts"][2].get("current").is_none());
    assert_eq!(results["receipts"][3]["status"], "duplicate");
    assert_eq!(results["receipts"][3]["version"], 3);
    assert_eq!(
        protected(&router, Method::GET, &playlist, Some(peer))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    let (_, changes) = protected(&router, Method::GET, &after, Some(peer)).await;
    let rows = changes["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["scope"], "personal");
    assert_eq!(rows[0]["kind"], "playlist");
    assert_eq!(rows[0]["entity_id"], json!(id));
    assert_eq!(rows[0]["version"], 3);
    assert_eq!(rows[0]["action"], "delete");
    assert!(rows[0].get("payload").is_none());
    assert_eq!(
        protected(&router, Method::GET, feed, Some(bob)).await.1["items"],
        json!([])
    );
    let (_, snapshot) = snapshot_post(&router, peer, Uuid::new_v4()).await;
    let page = format!("/v1/sync/snapshots/{}", snapshot["id"].as_str().unwrap());
    let (_, snapshot) = protected(&router, Method::GET, &page, Some(peer)).await;
    let rows = snapshot["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["entity_id"], json!(recording));
    let saved: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM playlist_items WHERE id = ?)")
            .bind(item.to_string())
            .fetch_one(&database)
            .await
            .unwrap();
    assert!(saved);
}

#[tokio::test]
async fn sync_edits_playlist_metadata_with_revision_checks_and_retry() {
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
    let id = Uuid::new_v4();
    let input = json!({"id":id,"title":"Mix","description":"Original"});
    let (status, before) = playlist_post(&router, owner, Uuid::new_v4(), &input).await;
    assert_eq!(status, StatusCode::CREATED);
    let list = format!("/v1/me/playlists/{id}");
    let edit = |seq, revision, payload| {
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"playlist_edit",
        "entity_id":id,"base_version":revision,"payload":payload})
    };
    let rename = json!({"operations":[edit(1,1,json!({"title":"After"}))]});
    sqlx::query(
        "CREATE TRIGGER reject_edit_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, owner, &rename).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        protected(&router, Method::GET, &list, Some(owner)).await.1,
        before
    );
    sqlx::query("DROP TRIGGER reject_edit_receipt")
        .execute(&database)
        .await
        .unwrap();
    let (_, applied) = sync_push(&router, owner, &rename).await;
    let receipt = &applied["receipts"][0];
    assert_eq!(receipt["status"], "applied");
    assert_eq!(receipt["version"], 2);
    assert_eq!(
        receipt["current"],
        json!({"id":id,"title":"After","description":"Original","revision":2,"item_count":0})
    );

    let batch = json!({"operations":[edit(2,1,json!({"title":"After"})),edit(3,2,json!({"title":"After"})),
        edit(4,2,json!({})),edit(5,2,json!({"description":null})),edit(6,2,json!({"title":"  "})),
        edit(7,2,json!({"description":"New description"}))]});
    let (_, replies) = sync_push(&router, owner, &batch).await;
    let results = replies["receipts"].as_array().unwrap();
    assert_eq!(results[0]["status"], "conflict");
    assert_eq!(results[0]["current"], receipt["current"]);
    assert_eq!(results[1]["status"], "duplicate");
    assert_eq!(results[1]["version"], 2);
    for rejected in &results[2..5] {
        assert_eq!(rejected["code"], "VALIDATION_FAILED");
    }
    assert_eq!(results[5]["status"], "applied");
    assert_eq!(
        results[5]["current"],
        json!({"id":id,"title":"After","description":"New description","revision":3,"item_count":0})
    );
    let (_, retry) = sync_push(&router, owner, &rename).await;
    assert_eq!(retry["receipts"][0]["status"], "duplicate");
    assert_eq!(retry["receipts"][0]["current"], receipt["current"]);
    let mut changed = rename.clone();
    changed["operations"][0]["payload"]["title"] = json!("Different");
    assert_eq!(
        sync_push(&router, owner, &changed).await.1["receipts"][0]["code"],
        "IDEMPOTENCY_MISMATCH"
    );

    let foreign = json!({"operations":[edit(1,3,json!({"title":"Foreign"}))]});
    let (_, denied) = sync_push(&router, bob, &foreign).await;
    assert_eq!(denied["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
    assert!(denied["receipts"][0].get("current").is_none());
    let feed = "/v1/sync/pull";
    let (_, private) = protected(&router, Method::GET, feed, Some(owner)).await;
    let changes = private["items"].as_array().unwrap();
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[1]["payload"], receipt["current"]);
    assert_eq!(changes[2]["payload"], results[5]["current"]);
    assert_eq!(
        protected(&router, Method::GET, feed, Some(bob)).await.1["items"],
        json!([])
    );
    sqlx::query("UPDATE playlists SET deleted_at = 1 WHERE id = ?")
        .bind(id.to_string())
        .execute(&database)
        .await
        .unwrap();
    let deleted = json!({"operations":[edit(8,3,json!({"title":"After deletion"}))]});
    let (_, denied) = sync_push(&router, owner, &deleted).await;
    assert_eq!(denied["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
}

#[tokio::test]
async fn sync_creates_private_playlists_once_and_unblocks_dependent_items() {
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
    let [playlist, track, create_id, item_op, item] = std::array::from_fn(|_| Uuid::new_v4());
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    let create = |key, seq, id, payload| {
        json!({"op_id":key,"local_seq":seq,"kind":"playlist_create",
        "entity_id":id,"payload":payload})
    };
    let created = create(
        create_id,
        1,
        playlist,
        json!({"title":"Offline mix","description":"Private"}),
    );
    let batch = json!({"operations":[created,{
        "op_id":item_op,"local_seq":2,"kind":"playlist_item","entity_id":playlist,
        "base_version":1,"depends_on":[create_id],
        "payload":{"action":"insert","item_id":item,"recording_id":track}
    }]});
    sqlx::query(
        "CREATE TRIGGER reject_create_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, owner, &batch).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let persisted: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM playlists), (SELECT count(*) FROM playlist_receipts),
                (SELECT count(*) FROM change_log)",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(persisted, (0, 0, 0));
    sqlx::query("DROP TRIGGER reject_create_receipt")
        .execute(&database)
        .await
        .unwrap();

    let (status, response) = sync_push(&router, owner, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let first = &response["receipts"][0];
    assert_eq!(first["status"], "applied");
    assert_eq!(first["version"], 1);
    assert_eq!(response["receipts"][1]["status"], "applied");
    assert_eq!(response["receipts"][1]["version"], 2);
    let (_, retried) = sync_push(&router, owner, &batch).await;
    assert_eq!(retried["receipts"][0]["status"], "duplicate");
    assert_eq!(retried["receipts"][0]["current"], first["current"]);
    assert_eq!(retried["receipts"][1]["status"], "duplicate");
    let input = json!({"id":playlist,"title":"Offline mix","description":"Private"});
    assert_eq!(
        playlist_post(&router, owner, create_id, &input).await,
        (StatusCode::CREATED, first["current"].clone())
    );

    let mut changed = batch.clone();
    changed["operations"][0]["payload"]["title"] = json!("Another title");
    let (_, mismatch) = sync_push(&router, owner, &changed).await;
    assert_eq!(mismatch["receipts"][0]["code"], "IDEMPOTENCY_MISMATCH");
    let mut invalid = create(Uuid::new_v4(), 3, Uuid::new_v4(), json!({"title":"Mix"}));
    invalid["base_version"] = json!(1);
    let rest_id = Uuid::new_v4();
    let rest_key = Uuid::new_v4();
    let rest = playlist_post(
        &router,
        owner,
        rest_key,
        &json!({"id":rest_id,"title":"Direct mix"}),
    )
    .await;
    assert_eq!(rest.0, StatusCode::CREATED);
    let (_, mixed) = sync_push(
        &router,
        owner,
        &json!({"operations":[invalid,
            create(rest_key,4,rest_id,json!({"title":"Direct mix"})),
            create(Uuid::new_v4(),5,playlist,json!({"title":"Different mix"}))
        ]}),
    )
    .await;
    assert_eq!(mixed["receipts"][0]["code"], "VALIDATION_FAILED");
    assert_eq!(mixed["receipts"][1]["status"], "duplicate");
    assert_eq!(mixed["receipts"][1]["current"], rest.1);
    assert_eq!(mixed["receipts"][2]["status"], "conflict");
    assert_eq!(mixed["receipts"][2]["version"], 2);
    let (_, foreign) = sync_push(
        &router,
        bob,
        &json!({"operations":[batch["operations"][0].clone()]}),
    )
    .await;
    assert_eq!(foreign["receipts"][0]["status"], "conflict");
    assert!(foreign["receipts"][0].get("current").is_none());
    assert!(foreign["receipts"][0].get("version").is_none());
    let feed = "/v1/sync/pull";
    let (_, private) = protected(&router, Method::GET, feed, Some(owner)).await;
    let changes = private["items"].as_array().unwrap();
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[0]["payload"], first["current"]);
    assert_eq!(changes[1]["version"], 2);
    assert_eq!(
        protected(&router, Method::GET, feed, Some(bob)).await.1["items"],
        json!([])
    );
    sqlx::query("UPDATE playlists SET deleted_at = 1 WHERE id = ?")
        .bind(rest_id.to_string())
        .execute(&database)
        .await
        .unwrap();
    let (_, tombstoned) = sync_push(
        &router,
        owner,
        &json!({"operations":[
            create(Uuid::new_v4(),6,rest_id,json!({"title":"Direct mix"}))
        ]}),
    )
    .await;
    assert_eq!(tombstoned["receipts"][0]["status"], "conflict");
    assert!(tombstoned["receipts"][0].get("current").is_none());
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("/v1/me/playlists/{rest_id}"),
            Some(owner)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn availability_snapshot_recovers_each_device_and_resumes_ordered_pull() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let first_device = Uuid::from_u128(1);
    let second_device = Uuid::from_u128(2);
    let (_, first) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        first_device,
    )
    .await;
    let (_, second) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        second_device,
    )
    .await;
    let first = first["access_token"].as_str().unwrap();
    let second = second["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let track = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    let feed = "/v1/sync/pull?include_likes=true&include_availability=true";
    let (status, start) = protected(&router, Method::GET, feed, Some(first)).await;
    assert_eq!(status, StatusCode::OK);
    let report = |seq, version, state| {
        json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"availability",
               "entity_id":track,"base_version":version,"payload":{"state":state}}]})
    };
    let (_, removed) = sync_push(&router, first, &report(1, 0, "removed")).await;
    let (_, available) = sync_push(&router, second, &report(1, 0, "available")).await;
    assert_eq!(
        sync_push(&router, bob, &report(1, 0, "missing")).await.0,
        StatusCode::OK
    );
    let like = set_like(&router, first, track, Uuid::new_v4(), true, 0).await;
    assert_eq!(like.0, StatusCode::OK);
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
        protected(&router, Method::GET, &expired, Some(first))
            .await
            .0,
        StatusCode::GONE
    );

    let key = Uuid::new_v4();
    let create = "/v1/sync/snapshots?include_likes=true&include_availability=true";
    let frozen = snapshot_post_at(&router, first, key, create).await;
    assert_eq!(frozen.0, StatusCode::CREATED);
    let (_, updated) = sync_push(&router, first, &report(2, 1, "available")).await;
    let (_, other) = sync_push(&router, bob, &report(2, 1, "removed")).await;
    assert_eq!(other["receipts"][0]["status"], "applied");
    let unlike = set_like(&router, first, track, Uuid::new_v4(), false, 1).await;
    assert_eq!(unlike.0, StatusCode::OK);
    assert_eq!(snapshot_post_at(&router, first, key, create).await, frozen);
    let mismatch =
        snapshot_post_at(&router, first, key, "/v1/sync/snapshots?include_likes=true").await;
    assert_eq!(mismatch.0, StatusCode::CONFLICT);
    assert_eq!(mismatch.1["code"], "IDEMPOTENCY_MISMATCH");

    let page = format!("/v1/sync/snapshots/{}", frozen.1["id"].as_str().unwrap());
    assert_eq!(
        protected(&router, Method::GET, &page, Some(bob)).await.0,
        StatusCode::NOT_FOUND
    );
    let (_, head) = protected(
        &router,
        Method::GET,
        &format!("{page}?limit=3"),
        Some(second),
    )
    .await;
    assert_eq!(head["items"][1]["payload"], like.1);
    assert_eq!(
        head["items"][2],
        json!({
            "seq":3, "scope":"personal", "kind":"availability", "entity_id":track,
            "action":"upsert", "version":1, "payload":removed["receipts"][0]["current"]
        })
    );
    let next = format!(
        "{page}?cursor={}",
        head["next_page_cursor"].as_str().unwrap()
    );
    let (_, tail) = protected(&router, Method::GET, &next, Some(second)).await;
    assert_eq!(tail["has_more"], false);
    assert_eq!(
        tail["items"],
        json!([{
            "seq":4, "scope":"personal", "kind":"availability", "entity_id":track,
            "action":"upsert", "version":1, "payload":available["receipts"][0]["current"]
        }])
    );
    let cursor = frozen.1["snapshot_cursor"].as_str().unwrap();
    for wrong_feed in [
        "/v1/sync/pull?include_likes=true",
        "/v1/sync/pull?include_availability=true",
    ] {
        assert_eq!(
            protected(
                &router,
                Method::GET,
                &format!("{wrong_feed}&cursor={cursor}"),
                Some(second)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    let resume = format!("{feed}&limit=1&cursor={cursor}");
    assert_eq!(
        protected(&router, Method::GET, &resume, Some(bob)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, page) = protected(&router, Method::GET, &resume, Some(second)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["version"], 2);
    assert_eq!(
        page["items"][0]["payload"],
        updated["receipts"][0]["current"]
    );
    assert_eq!(page["has_more"], true);
    let next = format!("{feed}&cursor={}", page["next_cursor"].as_str().unwrap());
    let (_, tail) = protected(&router, Method::GET, &next, Some(second)).await;
    assert_eq!(tail["has_more"], false);
    assert_eq!(tail["items"].as_array().unwrap().len(), 1);
    assert_eq!(tail["items"][0]["payload"], unlike.1);
    assert!(page["items"][0]["seq"].as_i64().unwrap() < tail["items"][0]["seq"].as_i64().unwrap());
}

#[tokio::test]
async fn availability_reports_are_private_device_scoped_and_retry_safe() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let first_device = Uuid::new_v4();
    let second_device = Uuid::new_v4();
    let (_, first) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        first_device,
    )
    .await;
    let (_, second) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        second_device,
    )
    .await;
    let first = first["access_token"].as_str().unwrap();
    let second = second["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let track = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();

    let list = "/v1/me/availability";
    assert_eq!(
        protected(&router, Method::GET, list, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let report = |seq, id, version, state| {
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"availability",
               "entity_id":id,"base_version":version,"payload":{"state":state}})
    };
    let initial = json!({"operations":[report(1,track,0,"available")]});
    sqlx::query(
        "CREATE TRIGGER reject_availability_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, first, &initial).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        protected(&router, Method::GET, list, Some(first)).await.1["items"],
        json!([])
    );
    sqlx::query("DROP TRIGGER reject_availability_receipt")
        .execute(&database)
        .await
        .unwrap();

    let (_, applied) = sync_push(&router, first, &initial).await;
    assert_eq!(applied["receipts"][0]["status"], "applied");
    assert_eq!(applied["receipts"][0]["version"], 1);
    let (_, retried) = sync_push(&router, first, &initial).await;
    assert_eq!(retried["receipts"][0]["status"], "duplicate");
    assert_eq!(
        retried["receipts"][0]["current"],
        applied["receipts"][0]["current"]
    );
    let mut changed = initial.clone();
    changed["operations"][0]["payload"]["state"] = json!("removed");
    let (_, mismatch) = sync_push(&router, first, &changed).await;
    assert_eq!(mismatch["receipts"][0]["code"], "IDEMPOTENCY_MISMATCH");

    let mut spoof = report(5, track, 2, "available");
    spoof["payload"]["device_id"] = json!(second_device);
    let mut unversioned = report(7, track, 0, "missing");
    unversioned.as_object_mut().unwrap().remove("base_version");
    let batch = json!({"operations":[report(2,track,0,"available"),report(3,track,0,"missing"),
                                     report(4,track,1,"removed"),spoof,
                                     report(6,Uuid::new_v4(),0,"available"),unversioned]});
    let (_, updated) = sync_push(&router, first, &batch).await;
    let receipts = updated["receipts"].as_array().unwrap();
    assert_eq!(receipts[0]["status"], "duplicate");
    assert_eq!(receipts[1]["code"], "SYNC_CONFLICT");
    assert_eq!(receipts[1]["current"], applied["receipts"][0]["current"]);
    assert_eq!(receipts[2]["version"], 2);
    assert_eq!(receipts[3]["code"], "VALIDATION_FAILED");
    assert_eq!(receipts[4]["code"], "TRACK_NOT_FOUND");
    assert_eq!(receipts[5]["status"], "conflict");
    // The same operation ID on another device must update only that device.
    let (_, independent) = sync_push(&router, second, &initial).await;
    assert_eq!(independent["receipts"][0]["status"], "applied");
    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("{list}?limit=1"),
        Some(second),
    )
    .await;
    assert_eq!(page["has_more"], true);
    let next = format!(
        "{list}?limit=1&cursor={}",
        page["next_cursor"].as_str().unwrap()
    );
    let (_, tail) = protected(&router, Method::GET, &next, Some(first)).await;
    assert_eq!(tail["has_more"], false);
    assert!(tail.get("next_cursor").is_none());
    let mut items = [page["items"][0].clone(), tail["items"][0].clone()];
    items.sort_by_key(|item| item["device_id"] != json!(first_device));
    assert_eq!(items[0], receipts[2]["current"]);
    assert_eq!(items[0]["state"], "removed");
    assert_eq!(items[1], independent["receipts"][0]["current"]);
    assert_eq!(items[1]["device_id"], json!(second_device));
    assert_eq!(items[1]["state"], "available");
    assert_eq!(
        protected(&router, Method::GET, &next, Some(bob)).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        protected(&router, Method::GET, list, Some(bob)).await.1["items"],
        json!([])
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/sync/pull?include_likes=true",
            Some(first)
        )
        .await
        .1["items"],
        json!([])
    );
    let log_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM change_log WHERE kind = 'availability'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(log_count, 3);
}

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

async fn sync_push(router: &Router, token: &str, body: &Value) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::post("/v1/sync/push")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 32768).await.unwrap();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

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

async fn snapshot_post(router: &Router, token: &str, key: Uuid) -> (StatusCode, Value) {
    snapshot_post_at(router, token, key, "/v1/sync/snapshots").await
}

async fn snapshot_post_at(
    router: &Router,
    token: &str,
    key: Uuid,
    path: &str,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::post(path)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header("Idempotency-Key", key.to_string())
                .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), 8192).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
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

async fn set_like(
    router: &Router,
    token: &str,
    id: Uuid,
    key: Uuid,
    active: bool,
    base: i64,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::put(format!("/v1/me/likes/{id}"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header("Idempotency-Key", key.to_string())
                .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
                .body(Body::from(
                    json!({"active":active,"base_version":base}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 32768).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn sync_pull_pages_visible_changes_and_rejects_foreign_or_expired_cursors() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let path = "/v1/sync/pull";
    let (status, error) = protected(&router, Method::GET, path, None).await;
    assert_eq!(
        (status, error["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("AUTH_SESSION_EXPIRED"))
    );
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let owner = owner["access_token"].as_str();
    let bob = bob["access_token"].as_str();
    let recording = json!({"title":"Common track","artists":["Artist"],"version_kind":"original","provenance":"manual"});
    let key = Uuid::new_v4();
    let published = propose(&router, owner, key, &recording).await;
    assert_eq!(published.0, StatusCode::CREATED);
    assert_eq!(propose(&router, owner, key, &recording).await, published);
    let private = json!({"id":Uuid::new_v4(),"title":"Private playlist"});
    assert_eq!(
        playlist_post(&router, owner.unwrap(), Uuid::new_v4(), &private)
            .await
            .0,
        StatusCode::CREATED
    );
    let shared = json!({"id":Uuid::new_v4(),"title":"Bob's playlist"});
    assert_eq!(
        playlist_post(&router, bob.unwrap(), Uuid::new_v4(), &shared)
            .await
            .0,
        StatusCode::CREATED
    );

    let (status, page) = protected(&router, Method::GET, &format!("{path}?limit=1"), owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], true);
    assert_eq!(
        page["items"],
        json!([{
            "seq":1,"scope":"catalog","kind":"recording","entity_id":published.1["id"],
            "version":1,"action":"upsert","payload":published.1
        }])
    );
    let next = format!("{path}?cursor={}", page["next_cursor"].as_str().unwrap());
    let (_, tail) = protected(&router, Method::GET, &next, owner).await;
    assert_eq!(tail["has_more"], false);
    assert_eq!(
        tail["items"],
        json!([{
            "seq":2,"scope":"personal","kind":"playlist","entity_id":private["id"],
            "version":1,"action":"upsert",
            "payload":{"id":private["id"],"title":private["title"],"revision":1,"item_count":0}
        }])
    );
    let (_, replay) = protected(&router, Method::GET, &next, owner).await;
    assert_eq!(replay["items"], tail["items"]);
    for query in [
        &next,
        &format!("{path}?cursor=invalid"),
        &format!("{path}?limit=251"),
    ] {
        assert_eq!(
            protected(&router, Method::GET, query, bob).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (_, bob_page) = protected(&router, Method::GET, path, bob).await;
    assert_eq!(bob_page["items"].as_array().unwrap().len(), 2);
    assert_eq!(bob_page["items"][1]["entity_id"], shared["id"]);

    drop(router);
    database.close().await;
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let router = auth_router(database.clone(), &directory.path().join("test-signing-key"))
        .await
        .unwrap();

    // Removing the retained prefix must leave a cursor at its watermark usable.
    sqlx::query("UPDATE sync_state SET retained_through = 3")
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("DELETE FROM change_log WHERE seq <= 3")
        .execute(&database)
        .await
        .unwrap();
    let current = format!("{path}?cursor={}", tail["next_cursor"].as_str().unwrap());
    let (status, empty) = protected(&router, Method::GET, &current, owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["has_more"], false);
    let (status, expired) = protected(&router, Method::GET, &next, owner).await;
    assert_eq!(
        (status, expired["code"].as_str()),
        (StatusCode::GONE, Some("CURSOR_EXPIRED"))
    );

    sqlx::query("INSERT INTO change_log (audience_id, scope, kind, entity_key, version, operation, created_at)
                 SELECT user_id, 'personal', 'playlist', id, 2, 'delete', 0 FROM playlists WHERE id = ?")
        .bind(private["id"].as_str().unwrap()).execute(&database).await.unwrap();
    let (_, deletion) = protected(&router, Method::GET, &current, owner).await;
    assert_eq!(
        deletion["items"],
        json!([{
            "seq":4,"scope":"personal","kind":"playlist","entity_id":private["id"],
            "version":2,"action":"delete"
        }])
    );

    sqlx::query("UPDATE sync_state SET epoch = lower(hex(randomblob(16)))")
        .execute(&database)
        .await
        .unwrap();
    let (status, expired) = protected(&router, Method::GET, &current, owner).await;
    assert_eq!(
        (status, expired["code"].as_str()),
        (StatusCode::GONE, Some("CURSOR_EXPIRED"))
    );
}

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

async fn playlist_post(
    router: &Router,
    token: &str,
    key: Uuid,
    body: &Value,
) -> (StatusCode, Value) {
    playlist_request(router, "/v1/me/playlists", token, key, body).await
}

async fn playlist_request(
    router: &Router,
    path: &str,
    token: &str,
    key: Uuid,
    body: &Value,
) -> (StatusCode, Value) {
    let mut request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("Idempotency-Key", key.to_string())
        .body(Body::from(body.to_string()))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    let result = router.clone().oneshot(request).await.unwrap();
    let status = result.status();
    let bytes = to_bytes(result.into_body(), 32768).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn searches_normalized_titles_credits_and_aliases() {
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
    let search = "/v1/catalog/search";
    assert_eq!(
        protected(&router, Method::GET, &format!("{search}?q=wave"), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let recording = json!({
        "title": "Лунная Ｗａｖｅ", "artists": ["Гость"], "version_kind": "live", "provenance": "manual"
    });
    let (_, wave) = propose(&router, Some(token), Uuid::new_v4(), &recording).await;
    let artist = wave["artists"][0]["id"].as_str().unwrap();
    let recording_id = wave["id"].as_str().unwrap();
    let (_, canonical) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=%D0%9B%D0%A3%D0%9D.+%2F+WAV+%D0%93%D0%9E%D0%A1%D0%A2&kind=recording"),
        Some(token),
    )
    .await;
    assert_eq!(canonical["items"][0]["recording"]["id"], recording_id);

    sqlx::query(
        "INSERT INTO names (id, kind, entity_id, value, search_key, name_kind, origin)
                 VALUES ('alias-1', 'artist', ?, 'Moon', 'moon', 'alias', 'manual')",
    )
    .bind(artist)
    .execute(&database)
    .await
    .unwrap();
    let mut second = recording;
    second["title"] = json!("Moon");
    second["artists"] = json!(["Other"]);
    let (_, direct) = propose(&router, Some(token), Uuid::new_v4(), &second).await;
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=moon&kind=recording&limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["recording"]["id"], direct["id"]);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=MOON&kind=recording&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(next["items"][0]["recording"]["id"], recording_id);
    assert_eq!(next["has_more"], false);
    let (_, artists) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=moon&kind=artist"),
        Some(token),
    )
    .await;
    assert_eq!(artists["items"][0]["artist"]["id"], artist);
    assert_eq!(
        artists["items"][0]["artist"]["alias_names"],
        json!(["Moon"])
    );

    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{search}?q=other&kind=recording&cursor={cursor}"),
            Some(token),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, literal) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=nope%22+OR+moon"),
        Some(token),
    )
    .await;
    assert_eq!(literal["items"], json!([]));

    sqlx::query("UPDATE recordings SET merged_to = ? WHERE id = ?")
        .bind(direct["id"].as_str().unwrap())
        .bind(recording_id)
        .execute(&database)
        .await
        .unwrap();
    let (_, merged) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=moon&kind=recording"),
        Some(token),
    )
    .await;
    assert_eq!(merged["items"].as_array().unwrap().len(), 1);
    sqlx::query("DELETE FROM names WHERE id = 'alias-1'")
        .execute(&database)
        .await
        .unwrap();
    let (_, removed) = protected(
        &router,
        Method::GET,
        &format!("{search}?q=moon&kind=artist"),
        Some(token),
    )
    .await;
    assert_eq!(removed["items"], json!([]));
}

#[tokio::test]
async fn publishes_metadata_once_and_keeps_conflicting_versions_separate() {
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
    let key = Uuid::new_v4();
    let studio = json!({
        "title": "Cafe\u{0301} Live",
        "artists": ["Гость", "主奏"],
        "version_kind": "studio",
        "duration_ms": 120000,
        "external_ids": { "isrc": "USABC2500001" },
        "provenance": "embedded_tags"
    });
    let (left, right) = tokio::join!(
        propose(&router, Some(token), key, &studio),
        propose(&router, Some(token), key, &studio)
    );
    assert_eq!(left.0, StatusCode::CREATED);
    assert_eq!(left, right);
    let published = left.1;
    assert_eq!(published["title"], studio["title"]);
    assert_eq!(published["artists"][0]["name"], "Гость");
    assert_eq!(published["artists"][1]["name"], "主奏");
    assert!(published.get("provenance").is_none());
    assert!(published.get("external_ids").is_none());

    let mut live = studio.clone();
    live["version_kind"] = json!("live");
    let (status, error) = propose(&router, Some(token), key, &live).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");
    let (status, other) = propose(&router, Some(token), Uuid::new_v4(), &live).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_ne!(other["id"], published["id"]);

    let evidence: Vec<(String, String, f64)> = sqlx::query_as(
        "SELECT field, origin, confidence FROM metadata_evidence WHERE entity_id = ? ORDER BY field",
    ).bind(published["id"].as_str().unwrap()).fetch_all(&database).await.unwrap();
    assert_eq!(
        evidence
            .iter()
            .map(|(field, _, _)| field.as_str())
            .collect::<Vec<_>>(),
        ["artists", "duration_ms", "isrc", "title", "version_kind"]
    );
    assert!(evidence
        .iter()
        .all(|(_, origin, confidence)| origin == "embedded_tags" && *confidence == 0.0));

    // The operation result remains replayable even after the canonical metadata changes.
    sqlx::query("UPDATE recordings SET title = 'Corrected' WHERE id = ?")
        .bind(published["id"].as_str().unwrap())
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        propose(&router, Some(token), key, &studio).await,
        (StatusCode::CREATED, published)
    );
    let (_, catalog) = protected(&router, Method::GET, "/v1/catalog/recordings", Some(token)).await;
    assert_eq!(catalog["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn rejects_inactive_and_invalid_proposals_and_rolls_back_partial_writes() {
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
    let key = Uuid::new_v4();
    let entry = json!({"title": "Track", "artists": ["Artist"], "version_kind": "original", "provenance": "manual"});
    assert_eq!(
        propose(&router, None, key, &entry).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut invalid = entry.clone();
    invalid["external_ids"] = json!({"url": "https://example.test"});
    assert_eq!(
        propose(&router, Some(token), key, &invalid).await.0,
        StatusCode::BAD_REQUEST
    );
    sqlx::query("UPDATE users SET status = 'must_change_password'")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        propose(&router, Some(token), key, &entry).await.0,
        StatusCode::FORBIDDEN
    );
    sqlx::query("UPDATE users SET status = 'active'")
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_receipt BEFORE INSERT ON recording_receipts
         BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        propose(&router, Some(token), key, &entry).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM recordings), (SELECT count(*) FROM artists),
                (SELECT count(*) FROM metadata_evidence), (SELECT count(*) FROM change_log)",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0, 0, 0));
    sqlx::query("DROP TRIGGER reject_receipt")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        propose(&router, Some(token), key, &entry).await.0,
        StatusCode::CREATED
    );
}

async fn propose(
    router: &Router,
    token: Option<&str>,
    key: Uuid,
    body: &Value,
) -> (StatusCode, Value) {
    let mut request = Request::post("/v1/catalog/recordings")
        .header(header::CONTENT_TYPE, "application/json")
        .header("Idempotency-Key", key.to_string());
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let mut request = request.body(Body::from(body.to_string())).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 32768).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn reads_the_shared_recording_catalog_and_follows_merged_ids() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str();
    let list = "/v1/catalog/recordings";
    assert_eq!(
        protected(&router, Method::GET, list, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(&router, Method::GET, list, token).await,
        (StatusCode::OK, json!({"items": [], "has_more": false}))
    );

    let first = "00000000-0000-4000-8000-000000000001";
    let second = "00000000-0000-4000-8000-000000000002";
    let redirect = "00000000-0000-4000-8000-000000000003";
    let previous = "00000000-0000-4000-8000-000000000004";
    sqlx::query("INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision, merged_to)
                 VALUES (?, 'Утро', 'утро', 12345, 'studio', 0, 1000, 1, NULL),
                        (?, 'Вечер', 'вечер', NULL, 'live', NULL, 1000, 1, NULL),
                        (?, 'Черновик', 'черновик', NULL, 'studio', NULL, 2000, 1, ?),
                        (?, 'Демо', 'демо', NULL, 'studio', NULL, 3000, 1, ?)")
        .bind(first).bind(second).bind(redirect).bind(first).bind(previous).bind(redirect)
        .execute(&database).await.unwrap();
    let lead = "10000000-0000-4000-8000-000000000001";
    let guest = "10000000-0000-4000-8000-000000000002";
    sqlx::query(
        "INSERT INTO artists (id, name, sort_key, country, created_at)
                 VALUES (?, 'Артист', 'артист', 'RU', 0), (?, 'Гость', 'гость', NULL, 0)",
    )
    .bind(lead)
    .bind(guest)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO recording_credits VALUES (?, 2, ?, 'featured'), (?, 1, ?, 'main')")
        .bind(first)
        .bind(guest)
        .bind(first)
        .bind(lead)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO names (id, kind, entity_id, value, search_key, name_kind, origin)
                 VALUES ('alias-1', 'artist', ?, 'Artist', 'artist', 'alias', 'manual')",
    )
    .bind(lead)
    .execute(&database)
    .await
    .unwrap();

    let (status, page) = protected(&router, Method::GET, &format!("{list}?limit=1"), token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["id"], second);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = protected(
        &router,
        Method::GET,
        &format!("{list}?cursor={cursor}"),
        token,
    )
    .await;
    assert_eq!(next["items"].as_array().unwrap().len(), 1);
    assert_eq!(next["items"][0]["id"], first);
    assert_eq!(next["has_more"], false);
    assert!(next.get("next_cursor").is_none());
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob_token = bob["access_token"].as_str();
    let (_, shared) = protected(&router, Method::GET, list, bob_token).await;
    assert_eq!(shared["items"][0], page["items"][0]);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{list}?cursor={cursor}"),
            bob_token
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, titles) = protected(&router, Method::GET, &format!("{list}?sort=title"), token).await;
    assert_eq!(titles["items"][0]["title"], "Вечер");
    assert_eq!(titles["items"][1]["title"], "Утро");
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{list}?sort=title&cursor={cursor}"),
            token
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        protected(&router, Method::GET, &format!("{list}?limit=0"), token)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    let track = format!("{list}/{previous}");
    let (status, body) = protected(&router, Method::GET, &track, token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({
            "id": first, "title": "Утро", "duration_ms": 12345, "version_kind": "studio",
            "explicit": false, "added_at": "1970-01-01T00:00:01Z", "artists": [
                {"id": lead, "name": "Артист", "country": "RU", "alias_names": ["Artist"]},
                {"id": guest, "name": "Гость", "alias_names": []}
            ]
        })
    );
    let missing = format!("{list}/{}", Uuid::new_v4());
    let (status, error) = protected(&router, Method::GET, &missing, token).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "TRACK_NOT_FOUND");
    sqlx::query("UPDATE users SET status = 'must_change_password'")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        protected(&router, Method::GET, &track, token).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn lists_only_owned_devices_and_revokes_all_sessions_of_the_selected_device() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let source = "127.0.0.1:1234";
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let (_, owner) = login(&router, source, "Владелец", PASSWORD, first).await;
    let (_, other_device) = login(&router, source, "Владелец", PASSWORD, second).await;
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let foreign = Uuid::new_v4();
    let (_, bob) = login(&router, source, "Bob", PASSWORD, foreign).await;
    let owner_token = owner["access_token"].as_str();
    let first_page_path = "/v1/me/devices?limit=1";
    let (status, page) = protected(&router, Method::GET, first_page_path, owner_token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = protected(
        &router,
        Method::GET,
        &format!("{first_page_path}&cursor={cursor}"),
        owner_token,
    )
    .await;
    assert_eq!(next["has_more"], false);
    assert_ne!(page["items"][0]["id"], next["items"][0]["id"]);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{first_page_path}&cursor={cursor}"),
            bob["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, error) = protected(
        &router,
        Method::DELETE,
        &format!("/v1/me/devices/{foreign}"),
        owner_token,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "DEVICE_NOT_FOUND");
    let revoke = format!("/v1/me/devices/{second}");
    for _ in 0..2 {
        assert_eq!(
            protected(&router, Method::DELETE, &revoke, owner_token)
                .await
                .0,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            other_device["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refresh(
            &router,
            other_device["refresh_token"].as_str().unwrap(),
            second,
            Uuid::new_v4()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", bob["access_token"].as_str())
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", owner_token)
            .await
            .0,
        StatusCode::OK
    );
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'revoke_device'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(audit, 1);
    database.close().await;
}

async fn refresh(
    app: &Router,
    token: &str,
    device_id: Uuid,
    request_id: Uuid,
) -> (StatusCode, Value) {
    let request = Request::post("/v1/auth/refresh")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
        .body(Body::from(
            json!({
                "refresh_token": token,
                "device_id": device_id,
                "request_id": request_id
            })
            .to_string(),
        ))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 8192).await.unwrap();
    (
        status,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}

#[tokio::test]
async fn refresh_rotates_once_and_replays_the_response_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let (database, router) = setup(path).await;
    let device = Uuid::new_v4();
    let (_, original) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = original["refresh_token"].as_str().unwrap();
    let request = Uuid::new_v4();
    let (first, repeated) = tokio::join!(
        refresh(&router, token, device, request),
        refresh(&router, token, device, request)
    );
    assert_eq!(first.0, StatusCode::OK);
    assert_eq!(first, repeated);
    assert_ne!(first.1["refresh_token"], original["refresh_token"]);
    assert_ne!(first.1["access_token"], original["access_token"]);
    assert_eq!(
        first.1["refresh_expires_at"],
        original["refresh_expires_at"]
    );
    let receipt: Vec<u8> = sqlx::query_scalar("SELECT sealed_response FROM refresh_receipts")
        .fetch_one(&database)
        .await
        .unwrap();
    let new_token = first.1["refresh_token"].as_str().unwrap();
    assert!(!receipt
        .windows(new_token.len())
        .any(|part| part == new_token.as_bytes()));
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            original["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    drop(router);
    database.close().await;
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    assert_eq!(refresh(&router, token, device, request).await, first);
    database.close().await;
}

#[tokio::test]
async fn an_old_token_reuse_revokes_only_its_family() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, original) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let (_, other) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let old = original["refresh_token"].as_str().unwrap();
    let id = Uuid::new_v4();
    let (status, rotated) = refresh(&router, old, device, id).await;
    assert_eq!(status, StatusCode::OK);
    let current = rotated["refresh_token"].as_str().unwrap();
    assert_eq!(
        refresh(&router, old, Uuid::new_v4(), Uuid::new_v4())
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refresh(&router, current, device, id).await.0,
        StatusCode::CONFLICT
    );
    let (status, latest) = refresh(&router, current, device, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        refresh(&router, old, device, id).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            latest["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        refresh(&router, old, device, Uuid::new_v4()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            latest["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            other["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::OK
    );
    database.close().await;
}

#[tokio::test]
async fn refresh_rolls_back_on_storage_failure_and_rejects_late_retries() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, original) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = original["refresh_token"].as_str().unwrap();
    let id = Uuid::new_v4();
    sqlx::query(
        "CREATE TRIGGER reject_refresh BEFORE UPDATE OF refresh_hash ON sessions
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        refresh(&router, token, device, id).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM refresh_receipts")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            original["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::OK
    );
    sqlx::query("DROP TRIGGER reject_refresh")
        .execute(&database)
        .await
        .unwrap();
    let (status, rotated) = refresh(&router, token, device, id).await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("UPDATE refresh_receipts SET retry_until = 0")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        refresh(&router, token, device, id).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            rotated["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    database.close().await;
}

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "Владелец", PASSWORD)
        .await
        .unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    (database, router)
}

async fn protected(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}

#[tokio::test]
async fn returns_the_authenticated_account_and_logout_revokes_only_that_session() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (status, _) = protected(&router, Method::GET, "/v1/me", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, first) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let (_, second) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let first_token = first["access_token"].as_str().unwrap();
    let second_token = second["access_token"].as_str().unwrap();

    let (status, user) = protected(&router, Method::GET, "/v1/me", Some(first_token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(user, first["user"]);
    assert_eq!(
        protected(&router, Method::POST, "/v1/auth/logout", Some(first_token))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let (status, error) = protected(&router, Method::GET, "/v1/me", Some(first_token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["code"], "AUTH_SESSION_EXPIRED");
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(second_token))
            .await
            .0,
        StatusCode::OK
    );
    database.close().await;
}

#[tokio::test]
async fn an_expired_access_token_or_a_revoked_device_cannot_read_the_account() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, session) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let access = session["access_token"].as_str().unwrap();
    let refresh = session["refresh_token"].as_str().unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(refresh))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    sqlx::query("UPDATE sessions SET access_expires_at = 0")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(access))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (_, updated) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    sqlx::query("UPDATE devices SET revoked_at = 1 WHERE id = ?")
        .bind(device.to_string())
        .execute(&database)
        .await
        .unwrap();
    let renewed_access = updated["access_token"].as_str().unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(renewed_access))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    database.close().await;
}

async fn login(
    router: &Router,
    ip: &str,
    name: &str,
    password: &str,
    device_id: Uuid,
) -> (StatusCode, Value) {
    let request = Request::post("/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo(ip.parse::<SocketAddr>().unwrap()))
        .body(Body::from(
            json!({
                "username": name,
                "password": password,
                "device": { "id": device_id, "name": "Smoke laptop", "platform": "windows" }
            })
            .to_string(),
        ))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        assert!(response.headers().contains_key(header::RETRY_AFTER));
    }
    let body = to_bytes(response.into_body(), 8192).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn issues_device_tokens_and_a_verifiable_grant_using_a_persistent_key() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (status, session) = login(&router, "127.0.0.1:1234", "ВЛАДЕЛЕЦ", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["user"]["role"], "admin");
    assert_eq!(session["user"]["username"], "Владелец");
    assert!(session["user"].get("password_hash").is_none());
    let row: (Vec<u8>, Vec<u8>) = sqlx::query_as("SELECT access_hash, refresh_hash FROM sessions")
        .fetch_one(&database)
        .await
        .unwrap();
    for (stored, field) in [(&row.0, "access_token"), (&row.1, "refresh_token")] {
        let token = session[field].as_str().unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(token).unwrap().len(), 32);
        assert_eq!(stored.as_slice(), &Sha256::digest(token)[..]);
    }

    let grant = session["offline_grant"].as_str().unwrap();
    let (signed, signature) = grant.rsplit_once('.').unwrap();
    let (header, payload) = signed.split_once('.').unwrap();
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).unwrap()).unwrap();
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap();
    assert_eq!(header["alg"], "Ed25519");
    let public_bytes = URL_SAFE_NO_PAD
        .decode(header["jwk"]["x"].as_str().unwrap())
        .unwrap();
    VerifyingKey::from_bytes(&public_bytes.try_into().unwrap())
        .unwrap()
        .verify_strict(
            signed.as_bytes(),
            &Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap(),
        )
        .unwrap();
    assert_eq!(claims["sub"], session["user"]["id"]);
    assert_eq!(claims["device_id"], device.to_string());
    assert_eq!(
        claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
        30 * 24 * 60 * 60
    );

    let key_path = directory.path().join("test-signing-key");
    let key_before = std::fs::read(&key_path).unwrap();
    let _reopened_router = auth_router(database.clone(), &key_path).await.unwrap();
    assert_eq!(std::fs::read(&key_path).unwrap(), key_before);
    std::fs::write(&key_path, b"truncated").unwrap();
    assert!(auth_router(database.clone(), &key_path).await.is_err());
    assert_eq!(std::fs::read(&key_path).unwrap(), b"truncated");
    database.close().await;
}

#[tokio::test]
async fn limits_the_same_normalized_account_even_across_sources() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    for (ip, name) in [
        ("127.0.0.1:1234", "ВЛАДЕЛЕЦ"),
        ("127.0.0.2:1234", "владелец"),
    ] {
        for _ in 0..5 {
            let (status, _) =
                login(&router, ip, name, "a wrong test password", Uuid::new_v4()).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
    }
    let (status, body) = login(
        &router,
        "127.0.0.3:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["code"], "RATE_LIMIT_EXCEEDED");
    database.close().await;
}

#[tokio::test]
async fn rejects_direct_remote_login_and_preserves_device_ownership() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (status, body) = login(&router, "192.0.2.1:1234", "Владелец", PASSWORD, device).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("AUTH_FORBIDDEN"))
    );

    let (status, _) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK);
    let second_user = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users",
    )
    .bind(second_user)
    .execute(&database)
    .await
    .unwrap();
    let (status, _) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, device).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK);
    let statuses: Vec<i64> = sqlx::query_scalar(
        "SELECT revoked_at IS NOT NULL FROM sessions ORDER BY revoked_at IS NULL",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(statuses, vec![1, 0]);
    database.close().await;
}

#[tokio::test]
async fn denies_unknown_credentials_and_limits_attempts_by_source() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    for attempt in 0..5 {
        let username = if attempt % 2 == 0 {
            "Владелец"
        } else {
            "unknown"
        };
        let (status, body) = login(
            &router,
            "127.0.0.1:1234",
            username,
            "a wrong test password",
            Uuid::new_v4(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["code"], "AUTH_INVALID_CREDENTIALS");
    }
    let (status, body) = login(
        &router,
        "127.0.0.1:8888",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["code"], "RATE_LIMIT_EXCEEDED");
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(sessions, 0);
    database.close().await;
}
