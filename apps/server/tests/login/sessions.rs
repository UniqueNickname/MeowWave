use axum::http::Method;
use axum::http::StatusCode;
use uuid::Uuid;

use super::support::{login, protected, setup, PASSWORD};

#[tokio::test]
async fn returns_the_authenticated_account_and_logout_revokes_only_that_session() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (status, _) = protected(&router, Method::GET, "/v1/me", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, first) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let (_, second) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let first_token = first["access_token"].as_str().unwrap();
    let second_token = second["access_token"].as_str().unwrap();

    let (status, user) = protected(&router, Method::GET, "/v1/me", Some(first_token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(user, first["user"]);
    assert_eq!(
        protected(&router, Method::POST, "/v1/auth/logout", Some(first_token))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let (status, error) = protected(&router, Method::GET, "/v1/me", Some(first_token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["code"], "AUTH_SESSION_EXPIRED");
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(second_token))
            .await
            .0,
        StatusCode::OK
    );
    database.close().await;
}

#[tokio::test]
async fn an_expired_access_token_or_a_revoked_device_cannot_read_the_account() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, session) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let access = session["access_token"].as_str().unwrap();
    let refresh = session["refresh_token"].as_str().unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(refresh))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    sqlx::query("UPDATE sessions SET access_expires_at = 0")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(access))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (_, updated) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    sqlx::query("UPDATE devices SET revoked_at = 1 WHERE id = ?")
        .bind(device.to_string())
        .execute(&database)
        .await
        .unwrap();
    let renewed_access = updated["access_token"].as_str().unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(renewed_access))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    database.close().await;
}
