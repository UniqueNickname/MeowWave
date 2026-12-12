use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::fixtures::seed_catalog;
use super::helpers::{all_items, collections, kind_of};
use super::support::{call, login, setup, user_id, PASSWORD};

#[tokio::test]
async fn another_user_gets_catalog_recommendations_without_the_owners_profile() {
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
    let items = all_items(&router, &guest, daily["id"].as_str().unwrap(), 50).await;
    assert!(!items.is_empty());
    let profile_version: Option<i64> =
        sqlx::query_scalar("SELECT profile_version FROM recommendation_runs WHERE id = ?")
            .bind(daily["id"].as_str().unwrap())
            .fetch_one(&database)
            .await
            .unwrap();
    assert!(profile_version.is_none());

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
