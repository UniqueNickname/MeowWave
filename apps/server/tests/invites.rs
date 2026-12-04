use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    Router,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "synthetic invitation test password";

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "owner", PASSWORD).await.unwrap();
    let app = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    (database, app)
}

async fn post(
    app: &Router,
    path: &str,
    body: Value,
    auth: Option<&str>,
    request_id: Option<Uuid>,
) -> (StatusCode, Value) {
    let mut request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = auth {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(id) = request_id {
        request = request.header("idempotency-key", id.to_string());
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 8192).await.unwrap();
    (
        status,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}

async fn password_login(app: &Router, username: &str) -> String {
    let (status, body) = post(
        app,
        "/v1/auth/login",
        json!({
            "username": username,
            "password": PASSWORD,
            "device": { "id": Uuid::new_v4(), "name": "PC", "platform": "windows" },
        }),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body["access_token"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn administrator_issues_an_invite_once_and_can_retry_with_the_same_key() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    let owner = password_login(&app, "owner").await;
    let request_id = Uuid::new_v4();
    let path = "/v1/admin/invites";
    let payload = json!({"label": "Library guest", "expires_in_seconds": 3600});
    let (first, replay) = tokio::join!(
        post(&app, path, payload.clone(), Some(&owner), Some(request_id)),
        post(&app, path, payload, Some(&owner), Some(request_id))
    );
    assert_eq!(first.0, StatusCode::CREATED);
    assert_eq!(first, replay);
    let code = first.1["token"].as_str().unwrap();
    let (stored_hash, label): (Vec<u8>, String) =
        sqlx::query_as("SELECT token_hash, label FROM invites")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(stored_hash.as_slice(), &Sha256::digest(code)[..]);
    assert_eq!(label, "Library guest");
    let (status, error) = post(
        &app,
        path,
        json!({"expires_in_seconds": 3600}),
        Some(&owner),
        Some(request_id),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'create_invite'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(audit, 1);
    sqlx::query("UPDATE invite_receipts SET retry_until = 0")
        .execute(&database)
        .await
        .unwrap();
    let (status, error) = post(
        &app,
        path,
        json!({"label": "Library guest", "expires_in_seconds": 3600}),
        Some(&owner),
        Some(request_id),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_INVITE_ALREADY_ISSUED");
    database.close().await;
}

#[tokio::test]
async fn invite_issuance_requires_an_active_administrator() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    let token = password_login(&app, "owner").await;
    let path = "/v1/admin/invites";
    let body = json!({"expires_in_seconds": 3600});
    assert_eq!(
        post(&app, path, body.clone(), None, Some(Uuid::new_v4()))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    sqlx::query("UPDATE users SET role = 'user'")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        post(&app, path, body.clone(), Some(&token), Some(Uuid::new_v4()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    sqlx::query("UPDATE users SET role = 'admin', status = 'must_change_password'")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        post(&app, path, body, Some(&token), Some(Uuid::new_v4()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM invites")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);
    database.close().await;
}
