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
const ARTIST_B: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e02";
const GROUP_ONE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11";
const RELEASE_ONE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21";
const RELEASE_TWO: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22";
const RELEASE_THREE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23";
const RECORDING_ONE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e31";
const RECORDING_TWO: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e32";

async fn seed_catalog(database: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO artists (id, name, sort_key, country, created_at) VALUES
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'Aria', 'aria', 'RU', 1),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e02', 'Sega', 'sega', NULL, 1);
         INSERT INTO names (id, kind, entity_id, value, search_key, language, name_kind, origin) VALUES
            ('5f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e02', 'artist', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'Ария', 'ария', 'ru', 'alias', 'seed'),
            ('5f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'release_group', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'Альбом Один', 'альбом один', 'ru', 'alias', 'seed'),
            ('5f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23', 'release', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23', 'Reissue Two', 'reissue two', NULL, 'alias', 'seed');
         INSERT INTO recordings (id, work_id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision, merged_to) VALUES
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e31', NULL, 'One', 'one', 100000, 'master', 0, 1000, 1, NULL),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e32', NULL, 'Two', 'two', 200000, 'master', NULL, 1001, 1, NULL),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e33', NULL, 'Three', 'three', NULL, 'live', 1, 1002, 1, NULL),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e34', NULL, 'Four', 'four', 400000, 'master', NULL, 1003, 1, NULL),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e35', NULL, 'One duplicate', 'one duplicate', 100000, 'master', NULL, 1004, 1,
             '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e31');
         INSERT INTO recording_credits (recording_id, position, artist_id, role) VALUES
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e31', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'artist'),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e32', 1, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e02', 'artist'),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e32', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'artist'),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e33', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e02', 'artist'),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e34', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e02', 'artist');
         INSERT INTO release_groups (id, title, sort_key, type, first_date, date_precision, created_at) VALUES
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'Album One', 'album one', 'album', '2020-01-01', 'day', 1),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12', 'Single Two', 'single two', 'single', NULL, 'unknown', 1);
         INSERT INTO releases (id, group_id, title, release_date, date_precision, territory, cover_ref, revision) VALUES
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'Album One', '2020-01-01', 'day', NULL, 'cover-one', 1),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12', 'Single Two', NULL, 'unknown', NULL, NULL, 1),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12', 'Single Two Reissue', '2021-05-05', 'year', 'RU', NULL, 1);
         INSERT INTO release_tracks (release_id, disc, position, recording_id) VALUES
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21', 1, 1, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e31'),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21', 1, 2, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e32'),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21', 2, 1, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e35'),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22', 1, 1, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e32'),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23', 1, 1, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e34');",
    )
    .execute(database)
    .await
    .unwrap();
}

fn ids(items: &Value) -> Vec<&str> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect()
}

#[path = "catalog_releases/details_and_paging.rs"]
mod details_and_paging;

#[path = "catalog_releases/search.rs"]
mod search;

#[path = "catalog_releases/sync.rs"]
mod release_sync;
