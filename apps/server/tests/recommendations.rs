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

const ARTIST_A: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01";
const ARTIST_B: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e02";
const ARTIST_C: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e03";
const RELEASE_NEW: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21";
const RELEASE_2010S: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22";
const RELEASE_2020S: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23";
const REC_FRESH_ONE: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e31";
const REC_FRESH_TWO: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e32";
const REC_EXPLICIT: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e60";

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

async fn login(router: &Router, name: &str, device_id: Uuid) -> String {
    let request = Request::post("/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
        .body(Body::from(
            json!({
                "username": name,
                "password": PASSWORD,
                "device": { "id": device_id, "name": "Smoke laptop", "platform": "windows" }
            })
            .to_string(),
        ))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let session: Value = serde_json::from_slice(&body).unwrap();
    session["access_token"].as_str().unwrap().to_owned()
}

async fn call(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        builder = builder.header("idempotency-key", key.to_string());
    }
    let request = if let Some(body) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let response = app.clone().oneshot(request).await.unwrap();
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

type SeedEntry = (String, &'static str, i64, i64);

// Каталог: десять записей 2010-х у исполнителя A (10 в лимит источника),
// девять записей 2020-х и одна явная у B, два свежих релиза три дня назад у C.
// Всего 22 доступные записи.
async fn seed_catalog(database: &SqlitePool, user_id: &str, device_id: &str) {
    let teens: Vec<String> = (40..50)
        .map(|index| format!("4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e{index}"))
        .collect();
    let twenties: Vec<String> = (50..59)
        .map(|index| format!("4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e{index}"))
        .collect();
    let groups: Vec<(&str, Vec<SeedEntry>)> = vec![
        (
            RELEASE_2010S,
            teens
                .iter()
                .enumerate()
                .map(|(index, id)| (id.clone(), ARTIST_A, 2000 + index as i64, 0))
                .collect(),
        ),
        (
            RELEASE_2020S,
            twenties
                .iter()
                .enumerate()
                .map(|(index, id)| (id.clone(), ARTIST_B, 1000 + index as i64, 0))
                .chain(std::iter::once((
                    REC_EXPLICIT.to_owned(),
                    ARTIST_B,
                    1200,
                    1,
                )))
                .collect(),
        ),
        (
            RELEASE_NEW,
            vec![
                (REC_FRESH_ONE.to_owned(), ARTIST_C, 900, 0),
                (REC_FRESH_TWO.to_owned(), ARTIST_C, 901, 0),
            ],
        ),
    ];
    let mut recordings = Vec::new();
    let mut credits = Vec::new();
    let mut tracks = Vec::new();
    let mut availability = Vec::new();
    for (release, entries) in &groups {
        for (position, (id, artist, added_at, explicit)) in entries.iter().enumerate() {
            recordings.push(format!(
                "('{id}', NULL, 'Track {position}', 'track {position}', 100000, 'master', \
                 {explicit}, {added_at}, 1, NULL)"
            ));
            credits.push(format!("('{id}', 0, '{artist}', 'credited')"));
            tracks.push(format!("('{release}', 1, {}, '{id}')", position + 1));
            availability.push(format!(
                "('{user_id}', '{device_id}', '{id}', 'available', 1, 1)"
            ));
        }
    }
    let recordings = recordings.join(",");
    let credits = credits.join(",");
    let tracks = tracks.join(",");
    let availability = availability.join(",");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO artists (id, name, sort_key, country, created_at) VALUES
            ('{ARTIST_A}', 'Aria', 'aria', 'RU', 1),
            ('{ARTIST_B}', 'Sega', 'sega', NULL, 1),
            ('{ARTIST_C}', 'Nova', 'nova', NULL, 1);
         INSERT INTO recordings (id, work_id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision, merged_to) VALUES
            {recordings};
         INSERT INTO recording_credits (recording_id, position, artist_id, role) VALUES
            {credits};
         INSERT INTO release_groups (id, title, sort_key, type, first_date, date_precision, created_at) VALUES
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'Now', 'now', 'album', date('now','-3 days'), 'day', 1),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12', 'Old', 'old', 'album', '2015-06-01', 'day', 1),
            ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e13', 'Recent', 'recent', 'album', '2022-03-03', 'day', 1);
         INSERT INTO releases (id, group_id, title, release_date, date_precision, territory, cover_ref, revision) VALUES
            ('{RELEASE_NEW}', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e11', 'Now', date('now','-3 days'), 'day', NULL, NULL, 1),
            ('{RELEASE_2010S}', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e12', 'Old', '2015-06-01', 'day', NULL, NULL, 1),
            ('{RELEASE_2020S}', '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e13', 'Recent', '2022-03-03', 'day', NULL, NULL, 1);
         INSERT INTO release_tracks (release_id, disc, position, recording_id) VALUES
            {tracks};
         INSERT INTO device_availability (user_id, device_id, recording_id, state, version, checked_at) VALUES
            {availability};
         INSERT INTO likes (user_id, entity_id, active, version, changed_at) VALUES
            ('{user_id}', '{REC_FRESH_ONE}', 1, 1, 100);
         INSERT INTO taste_profiles
            (user_id, version, source_watermark, credit_revision, config_version, profile, updated_at, valid_until)
         VALUES
            ('{user_id}', 1, 1, 1, 'listening-v1',
             json_object('long', json_object('artists', json_array(
               json_object('id', '{ARTIST_A}', 'weight', 0.8, 'negative', 0.0),
               json_object('id', '{ARTIST_B}', 'weight', 0.7, 'negative', 0.0),
               json_object('id', '{ARTIST_C}', 'weight', 0.6, 'negative', 0.0)))),
             1, 99999999999);",
    )))
    .execute(database)
    .await
    .unwrap();
}

async fn user_id(database: &SqlitePool, name: &str) -> String {
    sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(name)
        .fetch_one(database)
        .await
        .unwrap()
}

async fn collections(app: &Router, token: &str, query: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        &format!("/v1/me/recommendations/collections{query}"),
        Some(token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn kind_of(items: &Value, kind: &str) -> Value {
    items["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == kind)
        .cloned()
        .unwrap_or(Value::Null)
}

async fn all_items(app: &Router, token: &str, collection_id: &str, page_size: u8) -> Vec<Value> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let query = match &cursor {
            Some(cursor) => format!("?limit={page_size}&cursor={cursor}"),
            None => format!("?limit={page_size}"),
        };
        let (status, body) = call(
            app,
            Method::GET,
            &format!("/v1/me/recommendations/collections/{collection_id}/items{query}"),
            Some(token),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        items.extend(body["items"].as_array().unwrap().iter().cloned());
        match (body["has_more"].as_bool(), body["next_cursor"].as_str()) {
            (Some(true), Some(next)) => cursor = Some(next.to_owned()),
            _ => break,
        }
    }
    items
}

#[tokio::test]
async fn collections_are_published_once_and_paginated() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    let first = collections(&router, &token, "").await;
    let daily = kind_of(&first, "daily_mix");
    assert_eq!(daily["state"], json!("partial")); // 22 записи при цели 50
    assert_eq!(daily["config_version"], json!("recommendations-v2"));
    Uuid::parse_str(daily["id"].as_str().unwrap()).unwrap();
    let thematic: Vec<&Value> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == "thematic")
        .collect();
    assert_eq!(thematic.len(), 2);
    assert!(thematic
        .iter()
        .any(|item| item["template_id"] == json!("decade_2010s")
            && item["title_vars"]["decade"] == json!("2010")));

    // Повторный список не пересоздаёт снимки того же слота.
    let second = collections(&router, &token, "").await;
    assert_eq!(first, second);

    let filtered = collections(&router, &token, "?kind=thematic").await;
    assert_eq!(filtered["items"].as_array().unwrap().len(), 2);
    assert!(filtered["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["kind"] == "thematic"));
    let (status, body) = call(
        &router,
        Method::GET,
        "/v1/me/recommendations/collections?kind=bogus",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], json!("VALIDATION_FAILED"));

    // Дневный микс содержит весь доступный пул (квоты расслабляются при нехватке).
    let daily_items = all_items(&router, &token, daily["id"].as_str().unwrap(), 7).await;
    assert_eq!(daily_items.len(), 22);
    let positions: Vec<i64> = daily_items
        .iter()
        .map(|item| item["position"].as_i64().unwrap())
        .collect();
    assert_eq!(positions, (0..22).collect::<Vec<i64>>());
    assert!(daily_items
        .iter()
        .all(|item| item["provider_source_ids"] == json!([])));
    let ids: Vec<&str> = daily_items
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&REC_FRESH_ONE));

    // Недельная подборка: одна ведущая запись на релиз из окна шести дней.
    let weekly = kind_of(&first, "weekly_releases");
    let weekly_items = all_items(&router, &token, weekly["id"].as_str().unwrap(), 50).await;
    assert_eq!(weekly_items.len(), 1);
    assert_eq!(weekly_items[0]["recording_id"], json!(REC_FRESH_ONE));
    assert_eq!(weekly_items[0]["release_id"], json!(RELEASE_NEW));

    let teens = thematic
        .iter()
        .find(|item| item["template_id"] == json!("decade_2010s"))
        .unwrap();
    let teen_items = all_items(&router, &token, teens["id"].as_str().unwrap(), 50).await;
    assert_eq!(teen_items.len(), 10);

    let (status, body) = call(
        &router,
        Method::GET,
        &format!(
            "/v1/me/recommendations/collections/{}/items",
            Uuid::new_v4()
        ),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], json!("RECOMMENDATION_NOT_FOUND"));
}

#[tokio::test]
async fn stream_creation_replays_and_tracks_revisions() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    let body = json!({ "kind": "wave" });
    let key = Uuid::new_v4();
    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["revision"], json!(1));
    assert_eq!(created["state"], json!("ready"));
    assert_eq!(created["items"].as_array().unwrap().len(), 8);
    let stream_id = created["id"].as_str().unwrap().to_owned();

    // Повтор с тем же ключом и телом возвращает сохранённый ответ.
    let (status, replay) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replay, created);

    // Тот же ключ с другим телом — конфликт.
    let (status, conflict) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(key),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": REC_FRESH_ONE })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], json!("IDEMPOTENCY_MISMATCH"));

    // Без ключа идемпотентности — 400.
    let (status, _) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        None,
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Неверная expected_revision — конфликт синхронизации.
    let (status, conflict) = call(
        &router,
        Method::POST,
        &format!("/v1/me/recommendations/streams/{stream_id}/next"),
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "expected_revision": 99, "count": 5 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], json!("SYNC_CONFLICT"));

    // Следующий батч продолжает ревизию и не повторяет выданные записи.
    let issued: Vec<&str> = created["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap())
        .collect();
    let next_key = Uuid::new_v4();
    let (status, next) = call(
        &router,
        Method::POST,
        &format!("/v1/me/recommendations/streams/{stream_id}/next"),
        Some(&token),
        Some(next_key),
        Some(json!({ "expected_revision": 1, "count": 5 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(next["revision"], json!(2));
    assert_eq!(next["items"].as_array().unwrap().len(), 5);
    for item in next["items"].as_array().unwrap() {
        assert!(!issued.contains(&item["recording_id"].as_str().unwrap()));
    }

    // Повтор /next с тем же ключом идентичен.
    let (status, replay) = call(
        &router,
        Method::POST,
        &format!("/v1/me/recommendations/streams/{stream_id}/next"),
        Some(&token),
        Some(next_key),
        Some(json!({ "expected_revision": 1, "count": 5 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, next);

    // Неизвестный поток и поток с другого устройства — 404.
    let (status, missing) = call(
        &router,
        Method::POST,
        &format!("/v1/me/recommendations/streams/{}/next", Uuid::new_v4()),
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "expected_revision": 1, "count": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing["code"], json!("RECOMMENDATION_STREAM_NOT_FOUND"));
    let other_token = login(&router, "Владелец", Uuid::new_v4()).await;
    let (status, _) = call(
        &router,
        Method::POST,
        &format!("/v1/me/recommendations/streams/{stream_id}/next"),
        Some(&other_token),
        Some(Uuid::new_v4()),
        Some(json!({ "expected_revision": 2, "count": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn radio_station_seed_opens_carousel() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let seed = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e40".to_owned();

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    assert_eq!(items.len(), 8); // RADIO.md: запуск радио — 8 элементов
    assert_eq!(items[0]["recording_id"], json!(seed)); // семя открывает карусель

    let (status, radios) = call(
        &router,
        Method::GET,
        "/v1/me/recommendations/radios",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(radios["items"].as_array().unwrap().len(), 1);
    assert_eq!(radios["items"][0]["seed_kind"], json!("recording"));
    assert_eq!(radios["items"][0]["seed_id"], json!(seed));
    assert_eq!(radios["items"][0]["source"], json!("user"));

    // Второй поток с тем же семенем переиспользует станцию.
    let (status, _) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, radios) = call(
        &router,
        Method::GET,
        "/v1/me/recommendations/radios",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(radios["items"].as_array().unwrap().len(), 1);

    // Семя несуществующей записи — 404.
    let (status, missing) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": Uuid::new_v4() })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing["code"], json!("TRACK_NOT_FOUND"));
}

#[tokio::test]
async fn availability_filters_the_pool() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let teen_one = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e40";
    let teen_two = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e41";
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "UPDATE device_availability SET state = 'missing'
          WHERE recording_id IN ('{teen_one}', '{teen_two}');",
    )))
    .execute(&database)
    .await
    .unwrap();

    let listing = collections(&router, &token, "").await;
    let daily = kind_of(&listing, "daily_mix");
    let items = all_items(&router, &token, daily["id"].as_str().unwrap(), 50).await;
    let ids: Vec<&str> = items
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap())
        .collect();
    // 22 - 2 недоступных на устройстве. Явная запись не исключается (ADR-14):
    // explicit остаётся описательным флагом и фильтру не подвержен.
    assert_eq!(ids.len(), 20);
    assert!(ids.contains(&REC_EXPLICIT));
    assert!(!ids.contains(&teen_one) && !ids.contains(&teen_two));

    // Тематический шаблон 2010-х не публикуется: кандидатов меньше минимума.
    let thematic = collections(&router, &token, "?kind=thematic").await;
    assert_eq!(thematic["items"].as_array().unwrap().len(), 1);
    assert_eq!(thematic["items"][0]["template_id"], json!("decade_2020s"));
}

// Знакомые записи (лайки) для проверки стартовых долей ADR-15.
async fn seed_likes(database: &SqlitePool, user: &str, ids: &[&str]) {
    let values = ids
        .iter()
        .map(|id| format!("('{user}', '{id}', 1, 1, 100)"))
        .collect::<Vec<_>>()
        .join(",");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO likes (user_id, entity_id, active, version, changed_at) VALUES {values};"
    )))
    .execute(database)
    .await
    .unwrap();
}

fn familiar_positions(items: &[Value], familiar: &[&str]) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| familiar.contains(&item["recording_id"].as_str().unwrap()))
        .map(|(index, _)| index)
        .collect()
}

// ADR-15: волна стартует со знакомых 50/50 — четыре знакомые записи чередуются
// с четырьмя новыми на чётных позициях стартового батча.
#[tokio::test]
async fn wave_opens_with_half_familiar() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let (liked_one, liked_two, liked_three) =
        (recording_id(40), recording_id(41), recording_id(42));
    let familiar = [
        liked_one.as_str(),
        liked_two.as_str(),
        liked_three.as_str(),
        REC_FRESH_ONE, // уже лайкнута seed_catalog
    ];
    seed_likes(&database, &owner, &familiar[..3]).await;

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    assert_eq!(items.len(), 8);
    assert_eq!(familiar_positions(items, &familiar), vec![0, 2, 4, 6]);

    // История выдач содержит ровно те восемь записей батча.
    let issued = item_ids(items);
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM recommendation_issuances
         WHERE user_id = ? AND mechanism = 'wave' AND day = date('now')
         ORDER BY recording_id",
    )
    .bind(&owner)
    .fetch_all(&database)
    .await
    .unwrap();
    let mut expected = issued.clone();
    expected.sort();
    assert_eq!(stored, expected);
}

// ADR-15: радио 30/70 — семя открывает карусель, из семи оставшихся знакомые
// ровно две (квота округляется вниз), на позициях 1 и 4.
#[tokio::test]
async fn radio_fills_seventy_percent_fresh() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let seed = recording_id(40);
    let (liked_one, liked_two) = (recording_id(41), recording_id(42));
    let familiar = [liked_one.as_str(), liked_two.as_str(), REC_FRESH_ONE];
    seed_likes(&database, &owner, &familiar[..2]).await; // REC_FRESH_ONE уже лайкнута

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    assert_eq!(items.len(), 8);
    assert_eq!(items[0]["recording_id"], json!(seed)); // семя не из знакомых
    assert_eq!(familiar_positions(items, &familiar), vec![1, 4]);
}

// ADR-15: тематические подборки 10/90 — при квоте знакомых 3 из 30 две знакомые
// записи встают на первую и последнюю позицию десяти элементов темы.
#[tokio::test]
async fn thematic_keeps_familiar_to_a_tenth() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let (liked_one, liked_two) = (recording_id(40), recording_id(41));
    let familiar = [liked_one.as_str(), liked_two.as_str()];
    seed_likes(&database, &owner, &familiar).await;

    let ids = thematic_items(&router, &token, "decade_2010s").await;
    assert_eq!(ids.len(), 10);
    let familiar_ids: Vec<&str> = familiar.to_vec();
    let positions: Vec<usize> = ids
        .iter()
        .enumerate()
        .filter(|(_, id)| familiar_ids.contains(&id.as_str()))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(positions, vec![0, 9]);
}

#[tokio::test]
async fn another_user_gets_isolated_empty_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    let (status, invite) = call(
        &router,
        Method::POST,
        "/v1/admin/invites",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "expires_in_seconds": 3600 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{invite}");
    let invite = invite["token"].as_str().unwrap().to_owned();
    let guest_device = Uuid::new_v4();
    let (status, _) = call(
        &router,
        Method::POST,
        "/v1/auth/register",
        None,
        None,
        Some(json!({
            "invite": invite,
            "username": "Слушатель",
            "password": PASSWORD,
            "device": { "id": guest_device, "name": "PC", "platform": "windows" },
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let guest = login(&router, "Слушатель", guest_device).await;

    let listing = collections(&router, &guest, "").await;
    let daily = kind_of(&listing, "daily_mix");
    assert_eq!(daily["state"], json!("stale")); // нет доступных записей на устройстве
    let items = all_items(&router, &guest, daily["id"].as_str().unwrap(), 50).await;
    assert!(items.is_empty());

    let owner_daily = kind_of(&collections(&router, &token, "").await, "daily_mix");
    assert_ne!(daily["id"], owner_daily["id"]);

    // Чужие элементы подборки недоступны гостю.
    let (status, body) = call(
        &router,
        Method::GET,
        &format!(
            "/v1/me/recommendations/collections/{}/items",
            owner_daily["id"].as_str().unwrap()
        ),
        Some(&guest),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], json!("RECOMMENDATION_NOT_FOUND"));
}

// История выдач (MY_WAVE.md, RADIO.md): выдача фиксируется на сутки и мягко
// исключается в новых сессиях; при нехватке кандидатов окно сужается или снимается.
async fn seed_issuances(
    database: &SqlitePool,
    user: &str,
    mechanism: &str,
    day_offset: i64,
    ids: &[String],
) {
    let values = ids
        .iter()
        .map(|id| {
            format!(
                "('{user}', '{mechanism}', date('now','-{day_offset} day'), '{id}', \
                 cast(strftime('%s','now') as integer) * 1000 - {} * 86400000)",
                day_offset
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO recommendation_issuances \
           (user_id, mechanism, day, recording_id, issued_at) VALUES {values};"
    )))
    .execute(database)
    .await
    .unwrap();
}

// Квалифицированные прослушивания час назад (окно RADIO.md — 72 часа).
async fn seed_recent_listens(database: &SqlitePool, user: &str, device: &str, ids: &[String]) {
    let values = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            format!(
                "('{device}', 'attempt-{index}', '{user}', '{id}', 1, \
                 cast(strftime('%s','now') as integer) * 1000 - 3600000, \
                 cast(strftime('%s','now') as integer) * 1000, 50000, 1, 100000, 50000, \
                 '[[0,50000]]', '{{}}', 'finish', NULL)"
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO playback_attempts
           (device_id, attempt_id, user_id, recording_id, first_seq, started_at, ended_at,
            listened_ms, duration_seq, duration_ms, unique_ms, union_ranges, context, terminal, replay_of)
         VALUES {values};"
    )))
    .execute(database)
    .await
    .unwrap();
}

fn item_ids(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap().to_owned())
        .collect()
}

fn recording_id(index: u32) -> String {
    format!("4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e{index}")
}

#[tokio::test]
async fn wave_session_excludes_recent_issuances() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // 14 записей выданы волной два дня назад: кулдаун семидневного окна действует,
    // остальных как раз хватает на стартовый батч из восьми.
    let cooled: Vec<String> = (40..54).map(recording_id).collect();
    seed_issuances(&database, &owner, "wave", 2, &cooled).await;

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    let issued = item_ids(items);
    assert_eq!(issued.len(), 8);
    for id in &cooled {
        assert!(!issued.contains(id), "{id} в кулдауне");
    }

    // Новые выдачи той же транзакцией попадают в историю на текущие сутки.
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM recommendation_issuances
         WHERE user_id = ? AND mechanism = 'wave' AND day = date('now')
         ORDER BY recording_id",
    )
    .bind(&owner)
    .fetch_all(&database)
    .await
    .unwrap();
    let mut expected = issued.clone();
    expected.sort();
    assert_eq!(stored, expected);
}

#[tokio::test]
async fn wave_cooldown_relaxes_when_pool_runs_short() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // Весь пул выдан сегодня: семидневное и суточное окна не оставляют кандидатов,
    // поэтому мягкое исключение снимается — сессия всё равно собирает батч.
    let mut all: Vec<String> = (40..59).map(recording_id).collect();
    all.extend([recording_id(60), recording_id(31), recording_id(32)]);
    seed_issuances(&database, &owner, "wave", 0, &all).await;

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    assert_eq!(created["items"].as_array().unwrap().len(), 8);
}

// Упорядоченные recording_id элементов тематической коллекции шаблона.
async fn thematic_items(app: &Router, token: &str, template: &str) -> Vec<String> {
    let list = collections(app, token, "?kind=thematic").await;
    let collection = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["template_id"] == json!(template))
        .cloned()
        .unwrap_or_else(|| panic!("нет коллекции шаблона {template}"));
    all_items(app, token, collection["id"].as_str().unwrap(), 50)
        .await
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn thematic_penalty_sinks_last_week_picks() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // Пять записей темы выданы пять дней назад: мягкий штраф опускает их в конец,
    // но не исключает — коллекция по-прежнему содержит весь пул из десяти.
    let penalized: Vec<String> = (40..45).map(recording_id).collect();
    seed_issuances(&database, &owner, "thematic", 5, &penalized).await;

    let ids = thematic_items(&router, &token, "decade_2010s").await;
    assert_eq!(ids.len(), 10);
    let tail = &ids[ids.len() - penalized.len()..];
    for id in &penalized {
        assert!(tail.contains(id), "{id} должна быть в конце подбора");
    }
}

#[tokio::test]
async fn thematic_penalty_expires_after_the_week() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // Выдачи девятого дня уже за окном штрафа, пятого дня — внутри него.
    let stale: Vec<String> = (40..45).map(recording_id).collect();
    let fresh: Vec<String> = (45..47).map(recording_id).collect();
    seed_issuances(&database, &owner, "thematic", 9, &stale).await;
    seed_issuances(&database, &owner, "thematic", 5, &fresh).await;

    let ids = thematic_items(&router, &token, "decade_2010s").await;
    assert_eq!(ids.len(), 10);
    let tail = &ids[ids.len() - fresh.len()..];
    for id in &fresh {
        assert!(tail.contains(id), "{id} должна быть в конце подбора");
    }
    for id in &stale {
        assert!(!tail.contains(id), "{id} вне недельного окна штрафа");
    }
}

#[tokio::test]
async fn radio_carousel_excludes_recently_heard() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let seed = recording_id(40);
    let heard = [recording_id(41), recording_id(42), recording_id(43)];
    // Явно выбранное семя тоже слушано недавно, но окно на него не действует.
    let mut listened = vec![seed.clone()];
    listened.extend(heard.iter().cloned());
    seed_recent_listens(&database, &owner, &device.to_string(), &listened).await;

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    assert_eq!(items.len(), 8); // запуск радио — 8 элементов
    assert_eq!(items[0]["recording_id"], json!(seed)); // семя вне окна прослушивания
    let issued = item_ids(items);
    for id in heard {
        assert!(!issued.contains(&id), "{id} слушана недавно");
    }
}
