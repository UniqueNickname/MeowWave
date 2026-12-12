use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use serde_json::Value;
use uuid::Uuid;

use super::fixtures::{seed_catalog, REC_FRESH_ONE, RELEASE_NEW};
use super::helpers::{all_items, collections, kind_of};
use super::support::{call, login, setup, user_id};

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
    assert_eq!(daily["state"], json!("partial"));
    assert_eq!(daily["config_version"], json!("recommendations-v3"));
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

    // The three release groups each contribute two tracks across both segments.
    let daily_items = all_items(&router, &token, daily["id"].as_str().unwrap(), 2).await;
    assert_eq!(daily_items.len(), 6);
    let positions: Vec<i64> = daily_items
        .iter()
        .map(|item| item["position"].as_i64().unwrap())
        .collect();
    assert_eq!(positions, (0..6).collect::<Vec<i64>>());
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
async fn daily_mix_keeps_the_previous_snapshot_when_publication_fails() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let previous_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO recommendation_runs
        (id, user_id, kind, slot, config_version, state, published_at)
        VALUES (?, ?, 'daily_mix', '2000-01-01', 'fixture', 'ready', 1)",
    )
    .bind(&previous_id)
    .bind(&owner)
    .execute(&database)
    .await
    .unwrap();

    let listing = collections(&router, &token, "?kind=daily_mix").await;
    assert_eq!(kind_of(&listing, "daily_mix")["id"], previous_id);

    // Give the new slot enough independent candidates to publish, then fail its first item.
    sqlx::raw_sql(
        "WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<14)
         INSERT INTO artists (id,name,sort_key,created_at)
             SELECT printf('artist-%02d',i), printf('Artist %02d',i), printf('artist %02d',i), 0 FROM seq;
         WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<14)
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             SELECT printf('recording-%02d',i), 'Track', 'track', 'original', 0, 1 FROM seq;
         INSERT INTO recording_credits
             SELECT replace(id,'artist-','recording-'), 1, id, 'credited' FROM artists WHERE id LIKE 'artist-%';
         DELETE FROM taste_profiles;
         CREATE TRIGGER break_daily_item BEFORE INSERT ON recommendation_run_items
         BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
    ).execute(&database).await.unwrap();
    let listing = collections(&router, &token, "?kind=daily_mix").await;
    assert_eq!(kind_of(&listing, "daily_mix")["id"], previous_id);
    sqlx::query("DROP TRIGGER break_daily_item")
        .execute(&database)
        .await
        .unwrap();
    let published = collections(&router, &token, "?kind=daily_mix").await;
    assert_ne!(kind_of(&published, "daily_mix")["id"], previous_id);
}
