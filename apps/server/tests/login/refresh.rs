use axum::http::Method;
use axum::http::StatusCode;
use meowwave_server::auth::auth_router;
use meowwave_server::open_database;
use uuid::Uuid;

use super::support::{login, protected, refresh, setup, PASSWORD};

#[tokio::test]
async fn refresh_rotates_once_and_replays_the_response_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let (database, router) = setup(path).await;
    let device = Uuid::new_v4();
    let (_, original) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = original["refresh_token"].as_str().unwrap();
    let request = Uuid::new_v4();
    let (first, repeated) = tokio::join!(
        refresh(&router, token, device, request),
        refresh(&router, token, device, request)
    );
    assert_eq!(first.0, StatusCode::OK);
    assert_eq!(first, repeated);
    assert_ne!(first.1["refresh_token"], original["refresh_token"]);
    assert_ne!(first.1["access_token"], original["access_token"]);
    assert_eq!(
        first.1["refresh_expires_at"],
        original["refresh_expires_at"]
    );
    let receipt: Vec<u8> = sqlx::query_scalar("SELECT sealed_response FROM refresh_receipts")
        .fetch_one(&database)
        .await
        .unwrap();
    let new_token = first.1["refresh_token"].as_str().unwrap();
    assert!(!receipt
        .windows(new_token.len())
        .any(|part| part == new_token.as_bytes()));
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            original["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    drop(router);
    database.close().await;
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    assert_eq!(refresh(&router, token, device, request).await, first);
    database.close().await;
}

#[tokio::test]
async fn an_old_token_reuse_revokes_only_its_family() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, original) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let (_, other) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let old = original["refresh_token"].as_str().unwrap();
    let id = Uuid::new_v4();
    let (status, rotated) = refresh(&router, old, device, id).await;
    assert_eq!(status, StatusCode::OK);
    let current = rotated["refresh_token"].as_str().unwrap();
    assert_eq!(
        refresh(&router, old, Uuid::new_v4(), Uuid::new_v4())
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refresh(&router, current, device, id).await.0,
        StatusCode::CONFLICT
    );
    let (status, latest) = refresh(&router, current, device, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        refresh(&router, old, device, id).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            latest["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        refresh(&router, old, device, Uuid::new_v4()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            latest["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            other["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::OK
    );
    database.close().await;
}

#[tokio::test]
async fn refresh_rolls_back_on_storage_failure_and_rejects_late_retries() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, original) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = original["refresh_token"].as_str().unwrap();
    let id = Uuid::new_v4();
    sqlx::query(
        "CREATE TRIGGER reject_refresh BEFORE UPDATE OF refresh_hash ON sessions
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        refresh(&router, token, device, id).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM refresh_receipts")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            original["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::OK
    );
    sqlx::query("DROP TRIGGER reject_refresh")
        .execute(&database)
        .await
        .unwrap();
    let (status, rotated) = refresh(&router, token, device, id).await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("UPDATE refresh_receipts SET retry_until = 0")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        refresh(&router, token, device, id).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            rotated["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    database.close().await;
}

#[tokio::test]
async fn natural_refresh_expiry_is_distinct_from_confirmed_revocation() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, original) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = original["refresh_token"].as_str().unwrap();
    sqlx::query("UPDATE sessions SET expires_at = 0, access_expires_at = 0")
        .execute(&database)
        .await
        .unwrap();
    let (status, error) = refresh(&router, token, device, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["code"], "AUTH_REAUTH_REQUIRED");
    let (_, unknown) = refresh(&router, token, Uuid::new_v4(), Uuid::new_v4()).await;
    assert_eq!(unknown["code"], "AUTH_SESSION_EXPIRED");

    sqlx::query("UPDATE sessions SET revoked_at = 1")
        .execute(&database)
        .await
        .unwrap();
    let (_, error) = refresh(&router, token, device, Uuid::new_v4()).await;
    assert_eq!(error["code"], "AUTH_SESSION_REVOKED");
    sqlx::query("UPDATE devices SET revoked_at = 1")
        .execute(&database)
        .await
        .unwrap();
    let (_, error) = refresh(&router, token, device, Uuid::new_v4()).await;
    assert_eq!(error["code"], "DEVICE_REVOKED");
    sqlx::query("UPDATE users SET status = 'blocked'")
        .execute(&database)
        .await
        .unwrap();
    let (_, error) = refresh(&router, token, device, Uuid::new_v4()).await;
    assert_eq!(error["code"], "ACCOUNT_BLOCKED");
}
