use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::fixtures::{seed_catalog, REC_FRESH_ONE};
use super::support::{call, login, setup, user_id};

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
