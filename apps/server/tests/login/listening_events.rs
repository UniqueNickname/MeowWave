use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, protected, setup, sync_push, PASSWORD};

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
