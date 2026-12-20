use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, protected, set_like, setup, snapshot_post_at, sync_push, PASSWORD};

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
async fn download_observation_records_exact_source_without_authorizing_storage() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, login) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let token = login["access_token"].as_str().unwrap();
    let track = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO recording_sources VALUES ('fixture-source', ?, 'youtube', 'abcdefghijk')",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    let report = |seq, key: &str| {
        json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"availability",
               "entity_id":track,"base_version":0,"payload":{"state":"available",
               "download":{"provider":"youtube","external_key":key,"duration_ms":1000,
               "placement":{"artist":"Example artist","album":"Example album","release_date":"2025","disc":1,"track":2}}}}]})
    };
    let (_, rejected) = sync_push(&router, token, &report(1, "wrongtrack1")).await;
    assert_eq!(rejected["receipts"][0]["status"], "rejected");
    let (_, applied) = sync_push(&router, token, &report(2, "abcdefghijk")).await;
    assert_eq!(applied["receipts"][0]["status"], "applied");
    let duration: i64 = sqlx::query_scalar("SELECT duration_ms FROM storage_source_observations")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(duration, 1000);
    let artist: String = sqlx::query_scalar(
        "SELECT json_extract(placement,'$.artist') FROM storage_source_observations",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(artist, "Example artist");
    let (_, duplicate) = sync_push(&router, token, &report(3, "abcdefghijk")).await;
    assert_eq!(duplicate["receipts"][0]["status"], "duplicate");
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM storage_jobs), (SELECT count(*) FROM storage_authorized_audio)",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0));
    let canonical: Option<i64> =
        sqlx::query_scalar("SELECT duration_ms FROM recordings WHERE id=?")
            .bind(track.to_string())
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(canonical, None);
}

#[path = "availability/storage_audio.rs"]
mod storage_audio;

#[tokio::test]
async fn denied_download_artwork_does_not_prevent_a_later_plain_availability_report() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, login) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = login["access_token"].as_str().unwrap();
    let track = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO recording_sources VALUES ('fixture-source', ?, 'netease', '42')")
        .bind(track.to_string())
        .execute(&database)
        .await
        .unwrap();

    let report = |payload| {
        json!({"operations":[{
            "op_id":Uuid::new_v4(),"local_seq":1,"kind":"availability",
            "entity_id":track,"base_version":0,"payload":payload
        }]})
    };
    let (_, response) = sync_push(
        &router,
        token,
        &report(json!({
            "state":"available",
            "download":{
                "provider":"netease", "external_key":"42", "duration_ms":1000,
                "placement":{"artist_artwork_url":"https://p1.music.126.net/a/123.jpg"}
            }
        })),
    )
    .await;
    assert_eq!(response["receipts"][0]["status"], "rejected");
    assert_eq!(response["receipts"][0]["code"], "VALIDATION_FAILED");

    // Retry models the client's fresh operation ID after an optional observation
    // was rejected. It must not publish an unverified source observation.
    let (_, response) = sync_push(&router, token, &report(json!({"state":"available"}))).await;
    assert_eq!(response["receipts"][0]["status"], "applied");
    assert_eq!(
        response["receipts"][0]["current"]["device_id"],
        json!(device)
    );
    assert_eq!(
        response["receipts"][0]["current"]["recording_id"],
        json!(track)
    );
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM device_availability WHERE recording_id=? AND device_id=? AND state='available'),
                (SELECT count(*) FROM storage_source_observations),
                (SELECT count(*) FROM storage_jobs)",
    )
    .bind(track.to_string())
    .bind(device.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(counts, (1, 0, 0));
}
