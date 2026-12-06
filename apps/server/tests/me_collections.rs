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

async fn set_saved(
    app: &Router,
    path: &str,
    token: &str,
    key: Option<Uuid>,
    body: &Value,
) -> (StatusCode, Value) {
    let mut request = Request::put(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(key) = key {
        request = request.header("idempotency-key", key.to_string());
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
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

const ARTIST_A: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01";
const GROUP_ONE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11";
const GROUP_TWO: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12";
const GROUP_THREE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e13";
const GROUP_SINGLE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e14";

async fn seed_catalog(database: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO artists (id, name, sort_key, country, created_at) VALUES
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'Aria', 'aria', 'RU', 1);
         INSERT INTO release_groups (id, title, sort_key, type, first_date, date_precision, created_at) VALUES
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'One', 'one', 'album', '2020-01-01', 'day', 1),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12', 'Two', 'two', 'album', '2021-01-01', 'day', 1),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e13', 'Three', 'three', 'album', '2022-01-01', 'day', 1),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e14', 'Single', 'single', 'single', '2023-01-01', 'day', 1);",
    )
    .execute(database)
    .await
    .unwrap();
}

#[tokio::test]
async fn saved_collections_page_by_change_order_and_isolate_owners() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner = owner["access_token"].as_str().unwrap();

    for group in [GROUP_ONE, GROUP_TWO, GROUP_THREE] {
        let (status, saved) = set_saved(
            &router,
            &format!("/v1/me/albums/{group}"),
            owner,
            Some(Uuid::new_v4()),
            &json!({ "active": true, "base_version": 0 }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["entity_id"], group);
        assert_eq!(saved["active"], true);
        assert_eq!(saved["version"], 1);
        assert!(saved["changed_at"].is_string());
    }
    let (status, followed) = set_saved(
        &router,
        &format!("/v1/me/artists/{ARTIST_A}"),
        owner,
        Some(Uuid::new_v4()),
        &json!({ "active": true, "base_version": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(followed["entity_id"], ARTIST_A);

    let (_, page) = protected(&router, Method::GET, "/v1/me/albums?limit=1", Some(owner)).await;
    let ids: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["entity_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [GROUP_THREE]);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap().to_owned();

    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/me/albums?limit=1&cursor={cursor}"),
        Some(owner),
    )
    .await;
    assert_eq!(page["items"][0]["entity_id"], GROUP_TWO);
    let cursor = page["next_cursor"].as_str().unwrap().to_owned();

    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/me/albums?limit=1&cursor={cursor}"),
        Some(owner),
    )
    .await;
    assert_eq!(page["items"][0]["entity_id"], GROUP_ONE);
    assert_eq!(page["has_more"], false);
    assert!(page.get("next_cursor").is_none());

    // Unsaving hides the album without deleting the row.
    let (status, saved) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_TWO}"),
        owner,
        Some(Uuid::new_v4()),
        &json!({ "active": false, "base_version": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["version"], 2);
    assert_eq!(saved["active"], false);
    let (_, page) = protected(&router, Method::GET, "/v1/me/albums", Some(owner)).await;
    let ids: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["entity_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [GROUP_THREE, GROUP_ONE]);

    // Cursors are scoped to their owner and endpoint.
    let other = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users",
    )
    .bind(other.to_string())
    .execute(&database)
    .await
    .unwrap();
    let (_, outsider) = login(&router, "Bob", PASSWORD, Uuid::new_v4()).await;
    let outsider = outsider["access_token"].as_str().unwrap();
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/me/albums?cursor={cursor}"),
        Some(outsider),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/me/artists?cursor={cursor}"),
        Some(owner),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    let (status, error) =
        protected(&router, Method::GET, "/v1/me/albums?limit=0", Some(owner)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    database.close().await;
}

#[tokio::test]
async fn saved_collection_sets_validate_entities_and_replay_receipts() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner = owner["access_token"].as_str().unwrap();

    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        owner,
        None,
        &json!({ "active": true, "base_version": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        owner,
        Some(Uuid::new_v4()),
        &json!({ "active": true, "base_version": -1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let unknown = Uuid::new_v4();
    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/albums/{unknown}"),
        owner,
        Some(Uuid::new_v4()),
        &json!({ "active": true, "base_version": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "RELEASE_NOT_FOUND");
    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_SINGLE}"),
        owner,
        Some(Uuid::new_v4()),
        &json!({ "active": true, "base_version": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "RELEASE_NOT_FOUND");
    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/artists/{unknown}"),
        owner,
        Some(Uuid::new_v4()),
        &json!({ "active": true, "base_version": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "ARTIST_NOT_FOUND");

    let key = Uuid::new_v4();
    let save = json!({ "active": true, "base_version": 0 });
    let (status, first) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        owner,
        Some(key),
        &save,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["version"], 1);

    // Replaying the same idempotency key returns the stored response.
    let (status, replay) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        owner,
        Some(key),
        &save,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, first);
    // The same key with a different payload is rejected.
    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        owner,
        Some(key),
        &json!({ "active": false, "base_version": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");

    // A stale base version reports the current state.
    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        owner,
        Some(Uuid::new_v4()),
        &json!({ "active": false, "base_version": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "SYNC_CONFLICT");
    assert_eq!(error["params"]["current"]["version"], 1);
    assert_eq!(error["params"]["current"]["active"], true);

    // Setting the same value again is a no-op that keeps the version.
    let (status, again) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        owner,
        Some(Uuid::new_v4()),
        &json!({ "active": true, "base_version": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again, first);
    let changes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE kind = 'save_album' AND entity_key = ?",
    )
    .bind(GROUP_ONE)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(changes, 1);
    database.close().await;
}

#[tokio::test]
async fn sync_push_converges_saved_collections() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner = owner["access_token"].as_str().unwrap();

    let [save_id, again_id, stale_id, missing_id] = std::array::from_fn(|_| Uuid::new_v4());
    let batch = json!({"operations": [
        {"op_id": save_id, "local_seq": 1, "kind": "save_album", "entity_id": GROUP_ONE,
         "base_version": 0, "payload": { "active": true }},
        {"op_id": Uuid::new_v4(), "local_seq": 2, "kind": "follow_artist", "entity_id": ARTIST_A,
         "base_version": 0, "payload": { "active": true }},
        {"op_id": again_id, "local_seq": 3, "kind": "save_album", "entity_id": GROUP_ONE,
         "base_version": 0, "payload": { "active": true }},
        {"op_id": stale_id, "local_seq": 4, "kind": "save_album", "entity_id": GROUP_ONE,
         "base_version": 0, "payload": { "active": false }},
        {"op_id": missing_id, "local_seq": 5, "kind": "save_album", "entity_id": Uuid::new_v4().to_string(),
         "base_version": 0, "payload": { "active": true }},
    ]});
    let (status, receipts) = sync_push(&router, owner, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let receipts = receipts["receipts"].as_array().unwrap().clone();
    assert_eq!(receipts[0]["status"], "applied");
    assert_eq!(receipts[0]["version"], 1);
    assert_eq!(receipts[0]["current"]["entity_id"], GROUP_ONE);
    assert_eq!(receipts[0]["current"]["active"], true);
    assert_eq!(receipts[1]["status"], "applied");
    assert_eq!(receipts[1]["version"], 1);
    assert_eq!(receipts[2]["status"], "duplicate");
    assert_eq!(receipts[3]["status"], "conflict");
    assert_eq!(receipts[3]["code"], "SYNC_CONFLICT");
    assert_eq!(receipts[3]["current"]["version"], 1);
    assert_eq!(receipts[4]["status"], "rejected");
    assert_eq!(receipts[4]["code"], "RELEASE_NOT_FOUND");

    // Resending the whole batch replays stored receipts; applied turns into duplicate.
    let (status, replay) = sync_push(&router, owner, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let replayed = replay["receipts"].as_array().unwrap().clone();
    assert_eq!(replayed.len(), receipts.len());
    for (index, receipt) in replayed.iter().enumerate() {
        assert_eq!(receipt["op_id"], receipts[index]["op_id"]);
        assert_eq!(receipt["current"], receipts[index]["current"]);
        assert_eq!(receipt.get("code"), receipts[index].get("code"));
    }
    assert_eq!(replayed[0]["status"], "duplicate");
    assert_eq!(replayed[1]["status"], "duplicate");
    assert_eq!(replayed[2]["status"], "duplicate");
    assert_eq!(replayed[3]["status"], "conflict");
    assert_eq!(replayed[4]["status"], "rejected");

    // The offline changes are visible over the online endpoints and feed.
    let (_, page) = protected(&router, Method::GET, "/v1/me/albums", Some(owner)).await;
    assert_eq!(page["items"][0]["entity_id"], GROUP_ONE);
    let (_, page) = protected(&router, Method::GET, "/v1/me/artists", Some(owner)).await;
    assert_eq!(page["items"][0]["entity_id"], ARTIST_A);

    let (_, feed) = protected(&router, Method::GET, "/v1/sync/pull", Some(owner)).await;
    let kinds: Vec<&str> = feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["save_album", "follow_artist"]);
    assert_eq!(feed["items"][0]["payload"], receipts[0]["current"]);

    let other = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users",
    )
    .bind(other.to_string())
    .execute(&database)
    .await
    .unwrap();
    let (_, outsider) = login(&router, "Bob", PASSWORD, Uuid::new_v4()).await;
    let outsider = outsider["access_token"].as_str().unwrap();
    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        outsider,
        Some(Uuid::new_v4()),
        &json!({ "active": false, "base_version": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["params"]["current"]["version"], 0);
    let (_, feed) = protected(&router, Method::GET, "/v1/sync/pull", Some(outsider)).await;
    assert_eq!(feed["items"], json!([]));
    database.close().await;
}
