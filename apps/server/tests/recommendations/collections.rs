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
