use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use serde_json::Value;
use uuid::Uuid;

use super::support::{login, protected, setup, sync_push, PASSWORD};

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
