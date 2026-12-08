use axum::http::Method;
use axum::http::StatusCode;
use meowwave_server::auth::auth_router;
use meowwave_server::open_database;
use serde_json::json;
use serde_json::Value;
use uuid::Uuid;

use super::support::{login, protected, setup, sync_push, PASSWORD};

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
