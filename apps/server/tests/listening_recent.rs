use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    Router,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "a synthetic account password";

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

async fn sync_push(app: &Router, token: &str, body: &Value) -> (StatusCode, Value) {
    let response = app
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

async fn login(
    router: &Router,
    name: &str,
    password: &str,
    device_id: Uuid,
) -> (StatusCode, Value) {
    let request = Request::post("/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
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
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

fn event(attempt: Uuid, recording: Uuid, seconds: u8, context: Value) -> Value {
    let id = Uuid::new_v4();
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    json!({"operations":[{"op_id":id,"local_seq":1,"kind":"listening_event","entity_id":id,
        "payload":{"event_id":id,"attempt_id":attempt,"recording_id":recording,"seq":1,
            "kind":"start","occurred_at":format!("2026-11-01T00:{minutes:02}:{seconds:02}Z"),
            "played_ms":0,"position_ms":0,"ranges":[],"speed":1,"context":context}}]})
}

#[tokio::test]
async fn recent_entities_group_playback_contexts_and_page_by_recency() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = owner["access_token"].as_str().unwrap();
    let [recording_one, recording_two, playlist, album] = std::array::from_fn(|_| Uuid::new_v4());
    for recording in [recording_one, recording_two] {
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                     VALUES (?, 'Track', 'track', 'original', 0, 1)",
        )
        .bind(recording.to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    let attempts = [
        (Uuid::new_v4(), recording_one, 10, json!({"kind":"track"})),
        (Uuid::new_v4(), recording_one, 20, json!({"kind":"track"})),
        (Uuid::new_v4(), recording_two, 30, json!({"kind":"track"})),
        (
            Uuid::new_v4(),
            recording_one,
            40,
            json!({"kind":"playlist","id":playlist}),
        ),
        (Uuid::new_v4(), recording_one, 50, json!({"kind":"wave"})),
        (Uuid::new_v4(), recording_one, 60, json!({"kind":"queue"})),
        (
            Uuid::new_v4(),
            recording_two,
            70,
            json!({"kind":"album","id":album}),
        ),
        (Uuid::new_v4(), recording_one, 80, json!({"kind":"radio"})),
    ];
    for (attempt, recording, seconds, context) in attempts {
        let (_, pushed) =
            sync_push(&router, token, &event(attempt, recording, seconds, context)).await;
        assert_eq!(pushed["receipts"][0]["status"], "applied", "{pushed}");
    }

    let path = "/v1/me/listening/recent";
    assert_eq!(
        protected(&router, Method::GET, path, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, page) = protected(&router, Method::GET, path, Some(token)).await;
    assert_eq!(status, StatusCode::OK);
    // The two launches of the first recording collapse into one entity, wave,
    // queue, and the id-less radio context stay outside the contract.
    assert_eq!(
        page,
        json!({"items":[
            {"id":album,"kind":"album","last_played_at":"2026-11-01T00:01:10Z"},
            {"id":playlist,"kind":"playlist","last_played_at":"2026-11-01T00:00:40Z"},
            {"id":recording_two,"kind":"track","last_played_at":"2026-11-01T00:00:30Z"},
            {"id":recording_one,"kind":"track","last_played_at":"2026-11-01T00:00:20Z"}
        ],"has_more":false})
    );
    assert!(page.get("next_cursor").is_none());

    let (status, first) = protected(
        &router,
        Method::GET,
        &format!("{path}?limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["items"][0]["id"], json!(album));
    assert_eq!(first["has_more"], true);
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();
    let (_, second) = protected(
        &router,
        Method::GET,
        &format!("{path}?limit=1&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(second["items"][0]["id"], json!(playlist));
    assert_eq!(second["has_more"], true);
    let second_cursor = second["next_cursor"].as_str().unwrap().to_owned();
    let (_, tail) = protected(
        &router,
        Method::GET,
        &format!("{path}?cursor={second_cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(
        tail["items"],
        json!([
            {"id":recording_two,"kind":"track","last_played_at":"2026-11-01T00:00:30Z"},
            {"id":recording_one,"kind":"track","last_played_at":"2026-11-01T00:00:20Z"}
        ])
    );
    assert_eq!(tail["has_more"], false);

    let foreign_user = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at)
         SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users",
    )
    .bind(foreign_user.to_string())
    .execute(&database)
    .await
    .unwrap();
    let (_, foreign) = login(&router, "Bob", PASSWORD, Uuid::new_v4()).await;
    let foreign = foreign["access_token"].as_str().unwrap();
    let (_, foreign_page) = protected(&router, Method::GET, path, Some(foreign)).await;
    assert_eq!(foreign_page["items"], json!([]));
    assert_eq!(foreign_page["has_more"], false);
    // Cursors bind to the owning account, the query filters, and history revisions.
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{path}?cursor={cursor}"),
            Some(foreign)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{path}?cursor=junk"),
            Some(token)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{path}?limit=0"),
            Some(token)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn collection_views_use_qualified_owned_playback_and_rank_by_frequency() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str().unwrap();
    let user: String = sqlx::query_scalar("SELECT id FROM users WHERE username = 'Владелец'")
        .fetch_one(&database)
        .await
        .unwrap();
    let recording = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();

    let [frequent, recent, deleted, skipped, old] =
        std::array::from_fn::<_, 5, _>(|_| Uuid::new_v4().to_string());
    for (id, name, removed) in [
        (&frequent, "Frequent", None),
        (&recent, "Recent", None),
        (&deleted, "Deleted", Some(1_i64)),
        (&skipped, "Skipped", None),
        (&old, "Old", None),
    ] {
        sqlx::query(
            "INSERT INTO playlists (id,user_id,title,revision,deleted_at) VALUES (?,?,?,1,?)",
        )
        .bind(id)
        .bind(&user)
        .bind(name)
        .bind(removed)
        .execute(&database)
        .await
        .unwrap();
    }
    for (id, offset, duration) in [
        (&frequent, 172_800_000_i64, 180_000_i64),
        (&frequent, 86_400_000, 180_000),
        (&recent, 60_000, 45_000),
        (&deleted, 30_000, 180_000),
        (&skipped, 10_000, 1000),
        (&old, 31 * 86_400_000, 180_000),
    ] {
        sqlx::query(
            "INSERT INTO playback_attempts
             (device_id,attempt_id,user_id,recording_id,first_seq,started_at,listened_ms,
              unique_ms,union_ranges,context)
             VALUES (?,?,?,?,1,CAST(unixepoch('subsec') * 1000 AS INTEGER) - ?,?,0,'[]',?)",
        )
        .bind(device.to_string())
        .bind(Uuid::new_v4().to_string())
        .bind(&user)
        .bind(&recording)
        .bind(offset)
        .bind(duration)
        .bind(json!({"kind":"playlist","id":id}).to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    let path = "/v1/me/listening/recent";
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("{path}?view=collections&limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["id"], recent);
    assert_eq!(page["items"][0]["playlist_title"], "Recent");
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, tail) = protected(
        &router,
        Method::GET,
        &format!("{path}?view=collections&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(tail["items"].as_array().unwrap().len(), 2);
    assert_eq!(tail["items"][0]["id"], frequent);
    assert_eq!(tail["items"][1]["id"], old);
    let (status, ranked) = protected(
        &router,
        Method::GET,
        &format!("{path}?view=frequent"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ranked["items"].as_array().unwrap().len(), 2);
    assert_eq!(ranked["items"][0]["id"], frequent);
    assert_eq!(ranked["items"][0]["listened_ms"], 360000);
    assert_eq!(ranked["items"][1]["id"], recent);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{path}?view=frequent&cursor={cursor}"),
            Some(token),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn thematic_history_groups_snapshots_but_opens_the_last_played_one() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str().unwrap();
    let user: String = sqlx::query_scalar("SELECT id FROM users WHERE username = 'Владелец'")
        .fetch_one(&database)
        .await
        .unwrap();
    let recording = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    let [older, newer] = std::array::from_fn::<_, 2, _>(|_| Uuid::new_v4().to_string());
    for (id, slot, offset) in [
        (&older, "2026-11-01", 172_800_000_i64),
        (&newer, "2026-11-04", 60_000),
    ] {
        sqlx::query(
            "INSERT INTO recommendation_runs
             (id,user_id,kind,slot,template_id,state,published_at,config_version,title_vars)
             VALUES (?,?,'thematic',?,'rock','ready',1,'fixture','{}')",
        )
        .bind(id)
        .bind(&user)
        .bind(slot)
        .execute(&database)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO playback_attempts
             (device_id,attempt_id,user_id,recording_id,first_seq,started_at,listened_ms,
              unique_ms,union_ranges,context)
             VALUES (?,?,?,?,1,CAST(unixepoch('subsec') * 1000 AS INTEGER) - ?,60000,0,'[]',?)",
        )
        .bind(device.to_string())
        .bind(Uuid::new_v4().to_string())
        .bind(&user)
        .bind(&recording)
        .bind(offset)
        .bind(json!({"kind":"thematic","id":id}).to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    for view in ["collections", "frequent"] {
        let path = format!("/v1/me/listening/recent?view={view}");
        let (status, page) = protected(&router, Method::GET, &path, Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["id"], newer);
        assert_eq!(page["items"][0]["identity_key"], "rock");
        assert_eq!(page["items"][0]["collection"]["id"], newer);
        assert_eq!(page["items"][0]["listened_ms"], 120000);
    }
}

#[path = "listening_recent/collection_types.rs"]
mod collection_types;
