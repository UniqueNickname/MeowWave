use axum::http::{Method, StatusCode};
use serde_json::Value;
use uuid::Uuid;

use super::fixtures::{seed_catalog, REC_EXPLICIT, REC_FRESH_ONE};
use super::support::{call, login, setup, user_id};

async fn profile(router: &axum::Router, token: &str) -> Value {
    let (status, profile) = call(
        router,
        Method::GET,
        "/v1/me/taste/profile",
        Some(token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{profile}");
    profile
}

#[tokio::test]
async fn library_taste_and_explicit_feedback_refresh_the_profile() {
    let directory = tempfile::tempdir().unwrap();
    let (db, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &device.to_string()).await;
    let initial = profile(&router, &token).await;
    assert_eq!(initial["short"]["recordings"].as_array().unwrap().len(), 1);
    sqlx::query(
        "INSERT INTO saved_albums
        SELECT ?, r.group_id, 1, 1, 1 FROM recordings a
        JOIN release_tracks t ON t.recording_id = a.id JOIN releases r ON r.id = t.release_id
        WHERE a.id = ?",
    )
    .bind(&owner)
    .bind(REC_EXPLICIT)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO followed_artists
        SELECT ?, c.artist_id, 1, 1, 1 FROM recording_credits c WHERE c.recording_id = ?",
    )
    .bind(&owner)
    .bind(REC_FRESH_ONE)
    .execute(&db)
    .await
    .unwrap();
    let saved = profile(&router, &token).await;
    assert_eq!(saved["short"]["recordings"].as_array().unwrap().len(), 11);
    assert!(
        saved["source_watermark"].as_i64().unwrap() > initial["source_watermark"].as_i64().unwrap()
    );
    let path = format!("/v1/me/taste/less-like-this/{REC_EXPLICIT}");
    for _ in 0..2 {
        assert_eq!(
            call(&router, Method::PUT, &path, Some(&token), None, None)
                .await
                .0,
            StatusCode::NO_CONTENT
        );
    }
    let feedback = profile(&router, &token).await;
    assert_eq!(
        feedback["source_watermark"].as_i64(),
        saved["source_watermark"].as_i64().map(|n| n + 1)
    );
    let negative = |profile: &Value| {
        profile["short"]["recordings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == REC_EXPLICIT)
            .unwrap()["negative"]
            .as_f64()
            .unwrap()
    };
    assert!(negative(&feedback) > 0.8);
    assert_eq!(
        call(&router, Method::DELETE, &path, Some(&token), None, None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(negative(&profile(&router, &token).await), 0.0);
}
