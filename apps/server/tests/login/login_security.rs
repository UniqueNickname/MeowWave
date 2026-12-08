use axum::http::StatusCode;
use uuid::Uuid;

use super::support::{login, setup, PASSWORD};

#[tokio::test]
async fn limits_the_same_normalized_account_even_across_sources() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    for (ip, name) in [
        ("127.0.0.1:1234", "ВЛАДЕЛЕЦ"),
        ("127.0.0.2:1234", "владелец"),
    ] {
        for _ in 0..5 {
            let (status, _) =
                login(&router, ip, name, "a wrong test password", Uuid::new_v4()).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
    }
    let (status, body) = login(
        &router,
        "127.0.0.3:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["code"], "RATE_LIMIT_EXCEEDED");
    database.close().await;
}

#[tokio::test]
async fn rejects_direct_remote_login_and_preserves_device_ownership() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (status, body) = login(&router, "192.0.2.1:1234", "Владелец", PASSWORD, device).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("AUTH_FORBIDDEN"))
    );

    let (status, _) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK);
    let second_user = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users",
    )
    .bind(second_user)
    .execute(&database)
    .await
    .unwrap();
    let (status, _) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, device).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK);
    let statuses: Vec<i64> = sqlx::query_scalar(
        "SELECT revoked_at IS NOT NULL FROM sessions ORDER BY revoked_at IS NULL",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(statuses, vec![1, 0]);
    database.close().await;
}

#[tokio::test]
async fn denies_unknown_credentials_and_limits_attempts_by_source() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    for attempt in 0..5 {
        let username = if attempt % 2 == 0 {
            "Владелец"
        } else {
            "unknown"
        };
        let (status, body) = login(
            &router,
            "127.0.0.1:1234",
            username,
            "a wrong test password",
            Uuid::new_v4(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["code"], "AUTH_INVALID_CREDENTIALS");
    }
    let (status, body) = login(
        &router,
        "127.0.0.1:8888",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["code"], "RATE_LIMIT_EXCEEDED");
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(sessions, 0);
    database.close().await;
}
