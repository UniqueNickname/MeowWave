use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, protected, setup, sync_push, PASSWORD};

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
