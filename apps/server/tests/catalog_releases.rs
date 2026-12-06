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

#[tokio::test]
async fn artist_and_release_details_follow_the_published_contract() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, artist) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(artist["id"], ARTIST_A);
    assert_eq!(artist["name"], "Aria");
    assert_eq!(artist["country"], "RU");
    assert_eq!(artist["alias_names"], json!(["Ария"]));
    let (status, error) = protected(
        &router,
        Method::GET,
        "/v1/catalog/artists/not-a-uuid",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    assert!(error["request_id"].is_string());
    let (status, unknown) = protected(
        &router,
        Method::GET,
        "/v1/catalog/artists/9f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e99",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(unknown["code"], "ARTIST_NOT_FOUND");

    let (status, release) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(release["id"], RELEASE_ONE);
    assert_eq!(release["group_id"], GROUP_ONE);
    assert_eq!(release["type"], "album");
    assert_eq!(release["release_date"], "2020-01-01");
    assert_eq!(release["date_precision"], "day");
    assert_eq!(release["cover_ref"], "cover-one");
    assert_eq!(ids(&release["artists"]), [ARTIST_A, ARTIST_B]);
    assert_eq!(release["artists"][0]["name"], "Aria");

    let (status, reissue) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_THREE}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reissue["type"], "single");
    assert!(!reissue.as_object().unwrap().contains_key("cover_ref"));
    assert!(!reissue.as_object().unwrap().contains_key("territory"));

    let (status, unknown) = protected(
        &router,
        Method::GET,
        "/v1/catalog/releases/9f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e99",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(unknown["code"], "RELEASE_NOT_FOUND");

    let (status, recordings) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}/recordings"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&recordings["items"]), [RECORDING_ONE, RECORDING_TWO]);
    assert_eq!(recordings["has_more"], false);
    assert!(!recordings.as_object().unwrap().contains_key("next_cursor"));
    assert_eq!(
        recordings["items"][0]["artists"][0]["id"],
        Value::String(ARTIST_A.to_string())
    );
    database.close().await;
}

#[tokio::test]
async fn artist_releases_and_release_recordings_walk_keyset_pages() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RELEASE_ONE]);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?limit=1&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RELEASE_TWO]);
    assert_eq!(page["has_more"], false);

    let (status, artist_b) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_B}/releases"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        ids(&artist_b["items"]),
        [RELEASE_ONE, RELEASE_THREE, RELEASE_TWO]
    );

    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}/recordings?limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RECORDING_ONE]);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}/recordings?limit=1&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RECORDING_TWO]);
    assert_eq!(page["has_more"], false);

    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?limit=0"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("/v1/catalog/releases/{RELEASE_ONE}"),
            None,
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    database.close().await;
}

#[tokio::test]
async fn cursors_never_cross_entities_or_users() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}/recordings?limit=1"),
        Some(token),
    )
    .await;
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_TWO}/recordings?cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?limit=1"),
        Some(token),
    )
    .await;
    let release_cursor = page["next_cursor"].as_str().unwrap();
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_B}/releases?cursor={release_cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let other = Uuid::new_v4();
    sqlx::query("INSERT INTO users SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(other.to_string())
        .execute(&database)
        .await
        .unwrap();
    let (_, outsider) = login(&router, "Bob", PASSWORD, Uuid::new_v4()).await;
    let outsider_token = outsider["access_token"].as_str().unwrap();
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?cursor={release_cursor}"),
        Some(outsider_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    database.close().await;
}

#[tokio::test]
async fn search_returns_release_cards_for_group_names_credits_and_aliases() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=album&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["kind"], "release");
    assert_eq!(items[0]["release"]["id"], RELEASE_ONE);
    assert_eq!(items[0]["release"]["group_id"], GROUP_ONE);
    assert_eq!(items[0]["release"]["type"], "album");
    assert_eq!(items[0]["release"]["date_precision"], "day");
    assert_eq!(ids(&items[0]["release"]["artists"]), [ARTIST_A, ARTIST_B]);
    assert_eq!(page["has_more"], false);
    assert!(!page.as_object().unwrap().contains_key("next_cursor"));

    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=single&kind=release&limit=1",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_TWO);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/search?q=single&kind=release&limit=1&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_THREE);
    assert_eq!(page["has_more"], false);
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/search?q=single&kind=recording&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    // Алиас группы релизов и алиас отдельного издания.
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=%D0%B0%D0%BB%D1%8C%D0%B1%D0%BE%D0%BC&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_ONE);
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=reissue&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_THREE);

    // Смешанный запрос: исполнитель, записи и издания по кредитам треков.
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=aria",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let kinds: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["artist", "recording", "recording", "release", "release"]
    );
    assert_eq!(page["items"][0]["artist"]["id"], ARTIST_A);
    assert_eq!(page["items"][3]["release"]["id"], RELEASE_ONE);
    assert_eq!(page["items"][4]["release"]["id"], RELEASE_TWO);

    // Переименование группы переиндексирует её издания.
    sqlx::query("UPDATE release_groups SET sort_key = 'renamed one' WHERE id = ?")
        .bind(GROUP_ONE)
        .execute(&database)
        .await
        .unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=renamed&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_ONE);
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=album&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page["items"].as_array().unwrap().is_empty());

    // Новое издание и его алиас попадают в индекс без ручного обновления.
    let new_release = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO releases (id, group_id, title, release_date, date_precision, territory, cover_ref, revision)
         VALUES (?, ?, 'Extra Cut', NULL, 'unknown', NULL, NULL, 1)",
    )
    .bind(&new_release)
    .bind(GROUP_ONE)
    .execute(&database)
    .await
    .unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/search?q={new_release}&kind=release"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page["items"].as_array().unwrap().is_empty());
    sqlx::query(
        "INSERT INTO names (id, kind, entity_id, value, search_key, language, name_kind, origin)
         VALUES (?, 'release', ?, 'Extra Cut', 'extra cut', NULL, 'alias', 'seed')",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&new_release)
    .execute(&database)
    .await
    .unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=extra&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["release"]["id"], new_release);
    database.close().await;
}
