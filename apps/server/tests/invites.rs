#[path = "support/desktop_fixture.rs"]
mod desktop_fixture;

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
    let app = desktop_fixture::with_operator(app, database.clone());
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

async fn issue(app: &Router) -> String {
    let owner = password_login(app, "owner").await;
    let (status, response) = post(
        app,
        "/v1/admin/invites",
        json!({"expires_in_seconds": 3600}),
        Some(&owner),
        Some(Uuid::new_v4()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    response["token"].as_str().unwrap().to_owned()
}

async fn register(
    app: &Router,
    invite: &str,
    username: &str,
    device_id: Uuid,
) -> (StatusCode, Value) {
    post(
        app,
        "/v1/auth/register",
        json!({
            "invite": invite,
            "username": username,
            "password": PASSWORD,
            "device": { "id": device_id, "name": "PC", "platform": "windows" },
        }),
        None,
        None,
    )
    .await
}

#[tokio::test]
async fn concurrent_registration_consumes_the_invite_once() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    let invite = issue(&app).await;
    let (first, second) = tokio::join!(
        register(&app, &invite, "listener-a", Uuid::new_v4()),
        register(&app, &invite, "listener-b", Uuid::new_v4()),
    );
    let (accepted, denied) = if first.0 == StatusCode::CREATED {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(accepted.0, StatusCode::CREATED);
    assert_eq!(accepted.1["user"]["role"], "user");
    assert_eq!(denied.0, StatusCode::UNAUTHORIZED);
    assert_eq!(denied.1["code"], "AUTH_INVALID_CREDENTIALS");
    let (used_by, account_count, audit_count): (String, i64, i64) = sqlx::query_as(
        "SELECT used_by, (SELECT count(*) FROM users), (SELECT count(*) FROM audit_log WHERE action = 'consume_invite')
         FROM invites WHERE used_at IS NOT NULL",
    )
    .fetch_one(&database).await.unwrap();
    assert_eq!(accepted.1["user"]["id"], used_by);
    assert_eq!((account_count, audit_count), (2, 1));
    let profile = Request::get("/v1/me")
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", accepted.1["access_token"].as_str().unwrap()),
        )
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(profile).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        accepted.1["user"]
    );
    let restored = password_login(&app, accepted.1["user"]["username"].as_str().unwrap()).await;
    assert!(!restored.is_empty());
    database.close().await;
}

#[tokio::test]
async fn expired_and_revoked_invites_do_not_create_accounts() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    let invite = issue(&app).await;
    sqlx::query("UPDATE invites SET expires_at = 0")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        register(&app, &invite, "listener", Uuid::new_v4()).await.0,
        StatusCode::UNAUTHORIZED
    );
    sqlx::query("UPDATE invites SET expires_at = 253402300799000, revoked_at = 1")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        register(&app, &invite, "listener", Uuid::new_v4()).await.0,
        StatusCode::UNAUTHORIZED
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 1);
    database.close().await;
}

#[tokio::test]
async fn a_registration_conflict_preserves_the_invite_and_creates_no_partial_account() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    let invite = issue(&app).await;
    let device: String = sqlx::query_scalar("SELECT id FROM devices")
        .fetch_one(&database)
        .await
        .unwrap();
    let (status, response) = register(&app, &invite, "OWNER", Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(response["code"], "AUTH_USERNAME_TAKEN");
    let (status, _) = register(&app, &invite, "listener", Uuid::parse_str(&device).unwrap()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let user_count: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(user_count, 1);
    assert_eq!(
        register(&app, &invite, "listener", Uuid::new_v4()).await.0,
        StatusCode::CREATED
    );
    database.close().await;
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
