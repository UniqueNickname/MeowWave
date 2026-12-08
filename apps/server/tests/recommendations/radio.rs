use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::fixtures::{recording_id, seed_catalog, seed_likes, seed_recent_listens, REC_FRESH_ONE};
use super::helpers::{familiar_positions, item_ids};
use super::support::{call, login, setup, user_id};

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
