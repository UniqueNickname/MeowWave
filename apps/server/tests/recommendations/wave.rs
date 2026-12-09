// ADR-15: волна стартует со знакомых 50/50 — четыре знакомые записи чередуются
// с четырьмя новыми на чётных позициях стартового батча.
use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::fixtures::{recording_id, seed_catalog, seed_issuances, seed_likes, REC_FRESH_ONE};
use super::helpers::{familiar_positions, item_ids};
use super::support::{call, login, setup, user_id};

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
