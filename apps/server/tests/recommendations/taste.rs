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

#[tokio::test]
async fn artist_dislike_is_independent_and_only_filters_future_generation() {
    use super::helpers::{all_items, collections, kind_of};

    let directory = tempfile::tempdir().unwrap();
    let (db, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &device.to_string()).await;
    let artist: String =
        sqlx::query_scalar("SELECT artist_id FROM recording_credits WHERE recording_id = ?")
            .bind(REC_FRESH_ONE)
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO followed_artists VALUES (?, ?, 1, 1, 1)")
        .bind(&owner)
        .bind(&artist)
        .execute(&db)
        .await
        .unwrap();
    let listing = collections(&router, &token, "").await;
    let daily = kind_of(&listing, "daily_mix");
    let id = daily["id"].as_str().unwrap();
    let published = all_items(&router, &token, id, 50).await;
    assert!(published
        .iter()
        .any(|item| item["recording_id"] == REC_FRESH_ONE));

    let path = format!("/v1/me/taste/disliked-artists/{artist}");
    let (status, before) = call(&router, Method::GET, &path, Some(&token), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(before["active"], false);
    for _ in 0..2 {
        assert_eq!(
            call(&router, Method::PUT, &path, Some(&token), None, None)
                .await
                .0,
            StatusCode::NO_CONTENT
        );
    }
    let (_, after) = call(&router, Method::GET, &path, Some(&token), None, None).await;
    assert_eq!(after["active"], true);
    let still_followed: bool = sqlx::query_scalar(
        "SELECT active FROM followed_artists WHERE user_id = ? AND entity_id = ?",
    )
    .bind(&owner)
    .bind(&artist)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(still_followed);
    assert_eq!(all_items(&router, &token, id, 50).await, published);

    let (status, wave) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(serde_json::json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{wave}");
    let blocked: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM recommendation_disliked_recordings WHERE user_id = ?",
    )
    .bind(&owner)
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(!blocked.is_empty());
    let items = wave["items"].as_array().unwrap();
    assert!(!items.is_empty());
    for item in items {
        assert!(!blocked.iter().any(|id| item["recording_id"] == id.as_str()));
    }

    assert_eq!(
        call(&router, Method::DELETE, &path, Some(&token), None, None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let (_, restored) = call(&router, Method::GET, &path, Some(&token), None, None).await;
    assert_eq!(restored["active"], false);
    assert_eq!(all_items(&router, &token, id, 50).await, published);
}

#[tokio::test]
async fn track_feedback_state_and_undo_for_regular_users_only_touch_exact_recordings() {
    use serde_json::json;

    let directory = tempfile::tempdir().unwrap();
    let (db, router) = setup(directory.path()).await;
    let owner_device = Uuid::new_v4();
    let owner_token = login(&router, "Владелец", owner_device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &owner_device.to_string()).await;
    let listener = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO users SELECT ?, 'Listener', 'listener',password_hash,'user',
         'active',1,created_at,updated_at FROM users WHERE id=?",
    )
    .bind(&listener)
    .bind(&owner)
    .execute(&db)
    .await
    .unwrap();
    let token = login(&router, "Listener", Uuid::new_v4()).await;
    let discovery = "/v1/me/taste/less-like-this/discovery/ne-t-650";
    let canonical = format!("/v1/me/taste/less-like-this/{REC_FRESH_ONE}");
    async fn read(router: &axum::Router, path: &str, token: Option<&str>) -> (StatusCode, Value) {
        call(router, Method::GET, path, token, None, None).await
    }
    let (status, _) = read(&router, discovery, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, snapshot) = read(&router, discovery, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snapshot, json!({"recording_id":null,"active":false}));
    assert_eq!(
        call(&router, Method::PUT, discovery, Some(&token), None, None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    let evidence =
        |id| {
            sqlx::query(
            "INSERT INTO metadata_evidence VALUES(?,'recording',?,'metadata',?,'netease',1,1,NULL)",
        )
        .bind(id)
        .bind(if id == "first" { REC_FRESH_ONE } else { REC_EXPLICIT })
        .bind(r#"{"discovery_id":"ne-t-650"}"#)
        .execute(&db)
        };
    evidence("first").await.unwrap();
    assert_eq!(
        read(&router, discovery, Some(&token)).await.1,
        json!({"recording_id":REC_FRESH_ONE,"active":false})
    );
    for _ in 0..2 {
        assert_eq!(
            call(&router, Method::PUT, discovery, Some(&token), None, None)
                .await
                .0,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        read(&router, &canonical, Some(&token)).await.1,
        json!({"recording_id":REC_FRESH_ONE,"active":true})
    );
    assert_eq!(
        read(&router, discovery, Some(&owner_token)).await.1,
        json!({"recording_id":REC_FRESH_ONE,"active":false})
    );

    evidence("ambiguous").await.unwrap();
    assert_eq!(
        read(&router, discovery, Some(&token)).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&router, Method::DELETE, discovery, Some(&token), None, None)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        read(&router, &canonical, Some(&token)).await.1["active"],
        true
    );
    sqlx::query("DELETE FROM metadata_evidence WHERE id='ambiguous'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        call(&router, Method::DELETE, discovery, Some(&token), None, None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        read(&router, discovery, Some(&token)).await.1["active"],
        false
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM taste_recording_feedback WHERE user_id=?"
        )
        .bind(&listener)
        .fetch_one(&db)
        .await
        .unwrap(),
        0,
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM disliked_artists WHERE user_id=?")
            .bind(&listener)
            .fetch_one(&db)
            .await
            .unwrap(),
        0,
    );
}
