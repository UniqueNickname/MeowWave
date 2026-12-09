use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    Router,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "a synthetic account password";
const REPLACEMENT: &str = "a replacement synthetic password";

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "Владелец", PASSWORD)
        .await
        .unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    (database, router)
}

async fn call(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => request.body(Body::empty()).unwrap(),
    };
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}

async fn login(
    router: &Router,
    name: &str,
    password: &str,
    device_id: Uuid,
) -> (StatusCode, Value) {
    let request = Request::post("/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
        .body(Body::from(
            json!({
                "username": name,
                "password": password,
                "device": { "id": device_id, "name": "Smoke laptop", "platform": "windows" }
            })
            .to_string(),
        ))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn owner_changes_the_password_after_checking_the_current_one() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = owner["access_token"].as_str().unwrap();
    let path = "/v1/auth/password";

    assert_eq!(
        call(
            &router,
            Method::POST,
            path,
            None,
            Some(&json!({
                "current_password": PASSWORD, "new_password": REPLACEMENT
            }))
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, error) = call(
        &router,
        Method::POST,
        path,
        Some(token),
        Some(&json!({
            "current_password": "a wrong synthetic password", "new_password": REPLACEMENT
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["code"], "AUTH_INVALID_CREDENTIALS");
    for body in [
        json!({"current_password": PASSWORD, "new_password": "short"}),
        json!({"current_password": "short", "new_password": REPLACEMENT}),
        json!({"current_password": PASSWORD}),
        json!({"current_password": PASSWORD, "new_password": REPLACEMENT, "role": "admin"}),
    ] {
        let (status, error) = call(&router, Method::POST, path, Some(token), Some(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error["code"], "VALIDATION_FAILED");
    }

    let before: (String, i64, String) = sqlx::query_as(
        "SELECT password_hash, version, status FROM users WHERE username_key = 'владелец'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    let (status, _) = call(
        &router,
        Method::POST,
        path,
        Some(token),
        Some(&json!({
            "current_password": PASSWORD, "new_password": REPLACEMENT
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let after: (String, i64, String) = sqlx::query_as(
        "SELECT password_hash, version, status FROM users WHERE username_key = 'владелец'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_ne!(after.0, before.0);
    assert_eq!(after.1, before.1 + 1);
    assert_eq!(after.2, "active");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'password_change' AND target_kind = 'user'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audited, 1);

    // The change keeps working sessions and only swaps the credential.
    let (status, me) = call(&router, Method::GET, "/v1/me", Some(token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["version"], json!(after.1));
    assert_eq!(
        login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&router, "Владелец", REPLACEMENT, Uuid::new_v4())
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn must_change_password_status_limits_access_and_clears_after_the_change() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = owner["access_token"].as_str().unwrap();
    let (_, second) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let second = second["access_token"].as_str().unwrap();
    sqlx::query("UPDATE users SET status = 'must_change_password'")
        .execute(&database)
        .await
        .unwrap();

    // Reading the account and revoking the session stay available in the status.
    assert_eq!(
        call(&router, Method::GET, "/v1/me", Some(token), None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(&router, Method::POST, "/v1/auth/logout", Some(second), None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    for other in [
        "/v1/me/preferences",
        "/v1/me/devices",
        "/v1/me/listening/recent",
    ] {
        assert_eq!(
            call(&router, Method::GET, other, Some(token), None).await.0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        call(
            &router,
            Method::POST,
            "/v1/auth/password",
            Some(token),
            Some(&json!({
                "current_password": "a wrong synthetic password", "new_password": REPLACEMENT
            }))
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _) = call(
        &router,
        Method::POST,
        "/v1/auth/password",
        Some(token),
        Some(&json!({
            "current_password": PASSWORD, "new_password": REPLACEMENT
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let status_after: String =
        sqlx::query_scalar("SELECT status FROM users WHERE username_key = 'владелец'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(status_after, "active");
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/me/preferences",
            Some(token),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
}
