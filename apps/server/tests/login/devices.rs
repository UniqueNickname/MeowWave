use axum::http::Method;
use axum::http::StatusCode;
use uuid::Uuid;

use super::support::{login, protected, refresh, setup, PASSWORD};

#[tokio::test]
async fn lists_only_owned_devices_and_revokes_all_sessions_of_the_selected_device() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let source = "127.0.0.1:1234";
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let (_, owner) = login(&router, source, "Владелец", PASSWORD, first).await;
    let (_, other_device) = login(&router, source, "Владелец", PASSWORD, second).await;
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let foreign = Uuid::new_v4();
    let (_, bob) = login(&router, source, "Bob", PASSWORD, foreign).await;
    let owner_token = owner["access_token"].as_str();
    let first_page_path = "/v1/me/devices?limit=1";
    let (status, page) = protected(&router, Method::GET, first_page_path, owner_token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = protected(
        &router,
        Method::GET,
        &format!("{first_page_path}&cursor={cursor}"),
        owner_token,
    )
    .await;
    assert_eq!(next["has_more"], false);
    assert_ne!(page["items"][0]["id"], next["items"][0]["id"]);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("{first_page_path}&cursor={cursor}"),
            bob["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, error) = protected(
        &router,
        Method::DELETE,
        &format!("/v1/me/devices/{foreign}"),
        owner_token,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "DEVICE_NOT_FOUND");
    let revoke = format!("/v1/me/devices/{second}");
    for _ in 0..2 {
        assert_eq!(
            protected(&router, Method::DELETE, &revoke, owner_token)
                .await
                .0,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            other_device["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refresh(
            &router,
            other_device["refresh_token"].as_str().unwrap(),
            second,
            Uuid::new_v4()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", bob["access_token"].as_str())
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", owner_token)
            .await
            .0,
        StatusCode::OK
    );
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'revoke_device'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(audit, 1);
    database.close().await;
}
