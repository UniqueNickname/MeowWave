#[path = "support/desktop_fixture.rs"]
mod desktop_fixture;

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
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "a synthetic owner password";

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "Владелец", PASSWORD)
        .await
        .unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    let router = desktop_fixture::with_operator(router, database.clone());
    (database, router)
}

async fn call_key(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        request = request.header("idempotency-key", key.to_string());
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

async fn login(router: &Router, name: &str, password: &str) -> Value {
    let (status, body) = call_key(
        router,
        Method::POST,
        "/v1/auth/login",
        None,
        None,
        Some(&json!({
            "username": name,
            "password": password,
            "device": { "id": Uuid::new_v4(), "name": "Smoke laptop", "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body
}

async fn owner_token(router: &Router) -> String {
    login(router, "Владелец", PASSWORD).await["access_token"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn create_user(router: &Router, token: &str, username: &str) -> String {
    let (status, created) = call_key(
        router,
        Method::POST,
        "/v1/admin/users",
        Some(token),
        Some(Uuid::new_v4()),
        Some(&json!({ "username": username, "role": "user" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let temporary = created["temporary_password"].as_str().unwrap();
    let session = login(router, username, temporary).await;
    let user_token = session["access_token"].as_str().unwrap();
    let (status, _) = call_key(
        router,
        Method::POST,
        "/v1/auth/password",
        Some(user_token),
        None,
        Some(&json!({
            "current_password": temporary,
            "new_password": "a replacement synthetic password",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    created["user"]["id"].as_str().unwrap().to_owned()
}

// Имитирует итог исполнителя: снимочный файл в серверном корне, digest и
// размер записаны в строку backups (проверка исполнительности — в юнит-тестах
// scheduler). Так интеграционный тест проверяет только контракт preview/commit.
async fn finish_backup(database: &SqlitePool, directory: &Path, backup_id: &str) {
    let backups = directory.join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    let file = backups.join(format!("{backup_id}.sqlite"));
    sqlx::query("VACUUM INTO ?")
        .bind(file.to_str().unwrap())
        .execute(database)
        .await
        .unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let sha256 = Sha256::digest(&bytes)
        .iter()
        .fold(String::new(), |mut acc, byte| {
            acc.push_str(&format!("{byte:02x}"));
            acc
        });
    sqlx::query(
        "UPDATE backups SET state = 'ready', size_bytes = ?2, sha256 = ?3, completed_at = 1
         WHERE id = ?1",
    )
    .bind(backup_id)
    .bind(i64::try_from(bytes.len()).unwrap())
    .bind(&sha256)
    .execute(database)
    .await
    .unwrap();
}

#[path = "admin_backups/backups.rs"]
mod backups;

#[path = "admin_backups/restore.rs"]
mod restore;
