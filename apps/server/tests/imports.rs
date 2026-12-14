use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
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
const RECORDING_AURORA: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21";
const RECORDING_COMET_TWO: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23";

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

async fn seed_catalog(database: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO artists (id, name, sort_key, country, created_at) VALUES
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'Aria', 'aria', 'RU', 1);
         INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision, merged_to) VALUES
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21', 'Aurora', 'aurora', 200000, 'original', 0, 10, 1, NULL),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22', 'Comet', 'comet', 180000, 'original', 0, 11, 1, NULL),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23', 'Comet', 'comet', 180500, 'original', 0, 12, 1, NULL);
         INSERT INTO recording_credits (recording_id, position, artist_id, role) VALUES
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'primary'),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'primary'),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'primary');",
    )
    .execute(database)
    .await
    .unwrap();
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

async fn post_json(
    app: &Router,
    path: &str,
    token: &str,
    key: Option<Uuid>,
    body: &Value,
) -> (StatusCode, Value) {
    let mut request = Request::post(path)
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

async fn get_json(app: &Router, path: &str, token: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::get(path)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
                .body(Body::empty())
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

fn preview_body() -> Value {
    json!({
        "source": "spotify",
        "items": [
            {
                "line_id": "row-1",
                "title": "Aurora",
                "artists": ["Aria"],
                "duration_ms": 200400,
                "provider_ref": "spotify:track:aurora"
            },
            {
                "line_id": "row-2",
                "title": "Comet",
                "artists": ["Aria"],
                "duration_ms": 180200
            },
            {
                "line_id": "row-3",
                "title": "Aurora",
                "artists": ["Aria"],
                "duration_ms": 200400,
                "provider_ref": "spotify:track:aurora"
            },
            {
                "line_id": "row-4",
                "title": "Неизвестный трек ZZZ",
                "artists": ["Никто"]
            }
        ]
    })
}

#[tokio::test]
async fn import_preview_matches_confirm_and_replays_idempotently() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, created) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &preview_body(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let preview = &created["preview"];
    assert_eq!(preview["state"], "open");
    assert_eq!(preview["counts"]["exact"], 1);
    assert_eq!(preview["counts"]["probable"], 1);
    assert_eq!(preview["counts"]["duplicate"], 1);
    assert_eq!(preview["counts"]["unmatched"], 1);
    assert!(created["previously_applied"].is_null());
    let preview_id = preview["id"].as_str().unwrap().to_owned();
    let items = preview["items"].as_array().unwrap();
    assert_eq!(items[0]["state"], "exact");
    assert_eq!(items[0]["recording"]["id"], RECORDING_AURORA);
    assert_eq!(items[1]["state"], "probable");
    assert_eq!(items[1]["candidates"].as_array().unwrap().len(), 2);
    assert_eq!(items[2]["state"], "duplicate");
    assert_eq!(items[2]["duplicate_of"], 0);
    assert_eq!(items[3]["state"], "unmatched");

    let (status, fetched) = get_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}"),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["checksum"], preview["checksum"]);

    // Однозначное совпадение импортируется, вероятное требует выбора, дубль пропускается.
    let confirm = json!({
        "playlist": {
            "id": Uuid::new_v4(),
            "title": "Импорт из Spotify",
            "description": null
        },
        "resolutions": [
            { "line_id": "row-2", "recording_id": RECORDING_COMET_TWO }
        ],
        "skip": ["row-4"]
    });
    let idempotency = Uuid::new_v4();
    let (status, applied) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}/confirm"),
        token,
        Some(idempotency),
        &confirm,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let playlist_id = applied["playlist"]["id"].as_str().unwrap().to_owned();
    assert_eq!(applied["imported"].as_array().unwrap().len(), 2);
    assert_eq!(applied["skipped"], json!(["row-4"]));
    assert!(applied["unresolved"].as_array().unwrap().is_empty());
    assert_eq!(applied["playlist"]["revision"], 2);

    // Повтор запроса с тем же Idempotency-Key возвращает прошлый ответ без новых строк.
    let (status, replay) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}/confirm"),
        token,
        Some(idempotency),
        &confirm,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replay, applied);
    let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM playlist_items")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(items, 2);

    // Тот же ключ с другим телом — конфликт.
    let (status, error) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}/confirm"),
        token,
        Some(idempotency),
        &json!({
            "playlist": { "id": Uuid::new_v4(), "title": "Другой", "description": null },
            "resolutions": [],
            "skip": []
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");

    // Подтверждённый снимок нельзя применить повторно другим ключом.
    let (status, error) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}/confirm"),
        token,
        Some(Uuid::new_v4()),
        &confirm,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IMPORT_ALREADY_APPLIED");

    // Повторный импорт того же снимка помечен как уже импортированный.
    let (status, second) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &preview_body(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(second["preview"]["counts"]["already_imported"], 1);
    assert_eq!(second["preview"]["items"][0]["already_imported"], true);
    assert_eq!(
        second["previously_applied"]["playlist_id"],
        Value::String(playlist_id)
    );
    database.close().await;
}

#[tokio::test]
async fn expired_previews_are_rejected_and_previews_are_isolated_by_owner() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, created) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &preview_body(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let preview_id = created["preview"]["id"].as_str().unwrap().to_owned();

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
    let (status, error) = get_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}"),
        outsider,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "IMPORT_PREVIEW_NOT_FOUND");
    let (status, _) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}/confirm"),
        outsider,
        Some(Uuid::new_v4()),
        &json!({
            "playlist": { "id": Uuid::new_v4(), "title": "Чужой", "description": null },
            "resolutions": [],
            "skip": []
        }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Просроченный снимок переходит в expired и не подтверждается.
    sqlx::query("UPDATE import_previews SET expires_at = 1 WHERE id = ?")
        .bind(&preview_id)
        .execute(&database)
        .await
        .unwrap();
    let (status, fetched) = get_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}"),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["state"], "expired");
    let (status, error) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}/confirm"),
        token,
        Some(Uuid::new_v4()),
        &json!({
            "playlist": { "id": Uuid::new_v4(), "title": "Импорт", "description": null },
            "resolutions": [],
            "skip": []
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IMPORT_PREVIEW_EXPIRED");
    database.close().await;
}

#[tokio::test]
async fn preview_validation_and_unknown_recording_resolution_fail() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, error) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &json!({ "source": "telegram", "items": [] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let (status, error) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &json!({
            "source": "spotify",
            "items": [
                { "line_id": "row-1", "title": "Aurora", "artists": ["Aria"] },
                { "line_id": "row-1", "title": "Comet", "artists": ["Aria"] }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let (status, created) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &preview_body(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let preview_id = created["preview"]["id"].as_str().unwrap().to_owned();

    // Подтверждение без Idempotency-Key невозможно.
    let (status, error) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}/confirm"),
        token,
        None,
        &json!({
            "playlist": { "id": Uuid::new_v4(), "title": "Импорт", "description": null },
            "resolutions": [],
            "skip": []
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    // Выбор записи вне каталога отклоняется целиком.
    let (status, error) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}/confirm"),
        token,
        Some(Uuid::new_v4()),
        &json!({
            "playlist": { "id": Uuid::new_v4(), "title": "Импорт", "description": null },
            "resolutions": [
                { "line_id": "row-2", "recording_id": Uuid::new_v4() }
            ],
            "skip": []
        }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "TRACK_NOT_FOUND");
    let (status, fetched) = get_json(
        &router,
        &format!("/v1/me/imports/preview/{preview_id}"),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["state"], "open");
    database.close().await;
}

#[tokio::test]
async fn import_does_not_suggest_same_title_by_unrelated_artist() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();
    let (status, created) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &json!({
            "source": "json",
            "items": [
                {"line_id":"wrong-artist","title":"Aurora","artists":["Unrelated artist"]},
                {"line_id":"no-artist","title":"Aurora"}
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let items = &created["preview"]["items"];
    assert_eq!(items[0]["state"], "unmatched");
    assert!(items[0]["candidates"].is_null());
    assert_eq!(items[1]["state"], "probable");
    database.close().await;
}
