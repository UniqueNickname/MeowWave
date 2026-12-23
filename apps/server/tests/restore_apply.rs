#[path = "support/desktop_fixture.rs"]
mod desktop_fixture;

// Физическое восстановление (restore.rs): подтверждённый план исполняется при
// запуске сервера до занимания порта. Тест имитирует рестарт: стек закрывается,
// вызывается apply_pending_restore, база открывается заново на том же пути.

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
    restore::apply_pending_restore,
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

async fn create_user(router: &Router, token: &str, username: &str) {
    let (status, _) = call_key(
        router,
        Method::POST,
        "/v1/admin/users",
        Some(token),
        Some(Uuid::new_v4()),
        Some(&json!({ "username": username, "role": "user" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

// Имитирует итог исполнителя снимков (см. tests/admin_backups.rs).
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

async fn username_exists(database: &SqlitePool, username: &str) -> bool {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = ?1")
        .bind(username)
        .fetch_one(database)
        .await
        .unwrap();
    count == 1
}

async fn committed_plan(directory: &Path) -> (SqlitePool, String, String) {
    let (database, router) = setup(directory).await;
    let token = owner_token(&router).await;
    create_user(&router, &token, "До снимка").await;

    let (status, backup) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let backup_id = backup["id"].as_str().unwrap().to_owned();
    finish_backup(&database, directory, &backup_id).await;

    let (status, plan) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{backup_id}/restore-plan"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let plan_id = plan["id"].as_str().unwrap().to_owned();
    let (status, _) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    // Данные после снимка — восстановление должно их убрать.
    create_user(&router, &token, "После снимка").await;
    (database, backup_id, plan_id)
}

#[tokio::test]
async fn committed_restore_is_applied_on_restart_and_rotates_epoch() {
    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("server.sqlite");
    let (database, backup_id, plan_id) = committed_plan(directory.path()).await;
    assert!(username_exists(&database, "После снимка").await);
    let server_id_before: String =
        sqlx::query_scalar("SELECT server_id FROM server_identity WHERE singleton=1")
            .fetch_one(&database)
            .await
            .unwrap();
    let epoch_before: String =
        sqlx::query_scalar("SELECT epoch FROM sync_state WHERE singleton = 1")
            .fetch_one(&database)
            .await
            .unwrap();

    // An actual pre-restore pull cursor, not a fabricated epoch, must expire.
    let old_router = auth_router(database.clone(), &directory.path().join("test-signing-key"))
        .await
        .unwrap();
    let old_router = desktop_fixture::with_operator(old_router, database.clone());
    let token = owner_token(&old_router).await;
    let (status, page) = call_key(
        &old_router,
        Method::GET,
        "/v1/sync/pull",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let old_cursor = page["next_cursor"].as_str().unwrap();
    drop(old_router);

    // Рестарт: стек закрыт (router уже освобождён в committed_plan), слушатель
    // не занят — стартовый хук исполняет план.
    database.close().await;
    assert!(apply_pending_restore(&db_path).await.unwrap());
    assert!(
        !apply_pending_restore(&db_path).await.unwrap(),
        "повторный запуск не восстанавливает повторно"
    );

    let database = open_database(&db_path).await.unwrap();
    // Снимок откатил данные: пользователя из интервала после снимка нет.
    assert!(username_exists(&database, "До снимка").await);
    assert!(!username_exists(&database, "После снимка").await);

    // Задача закрыта succeeded, план переживает рестарт в квитанциях.
    let (status, succeeded_at): (String, Option<i64>) = sqlx::query_as(
        "SELECT status, succeeded_at FROM jobs WHERE kind = 'db_restore' AND slot = ?1",
    )
    .bind(&plan_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(status, "succeeded");
    assert!(succeeded_at.is_some());
    let committed_at: Option<i64> = sqlx::query_scalar(
        "SELECT committed_at FROM restore_plans WHERE id = ?1 AND backup_id = ?2",
    )
    .bind(&plan_id)
    .bind(&backup_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert!(committed_at.is_some());

    // Защитный снимок снят перед заменой и прошёл проверку.
    let (guard_count, guard_id): (i64, String) =
        sqlx::query_as("SELECT COUNT(*), MIN(id) FROM backups WHERE state = 'ready' AND id != ?1")
            .bind(&backup_id)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(guard_count, 1);
    assert!(directory
        .path()
        .join("backups")
        .join(format!("{guard_id}.sqlite"))
        .exists());

    // Epoch синхронизации заменён — старые курсоры клиентов не действуют.
    let epoch_after: String =
        sqlx::query_scalar("SELECT epoch FROM sync_state WHERE singleton = 1")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_ne!(epoch_before, epoch_after);
    let server_id_after: String =
        sqlx::query_scalar("SELECT server_id FROM server_identity WHERE singleton=1")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(server_id_before, server_id_after);

    let restored_router = auth_router(database.clone(), &directory.path().join("test-signing-key"))
        .await
        .unwrap();
    let restored_router = desktop_fixture::with_operator(restored_router, database.clone());
    let token = owner_token(&restored_router).await;
    let (status, expired) = call_key(
        &restored_router,
        Method::GET,
        &format!("/v1/sync/pull?cursor={old_cursor}"),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(
        (status, expired["code"].as_str()),
        (StatusCode::GONE, Some("CURSOR_EXPIRED"))
    );
    let (status, new_page) = call_key(
        &restored_router,
        Method::GET,
        "/v1/sync/pull",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(new_page["next_cursor"].as_str().unwrap(), old_cursor);
    drop(restored_router);

    // Аудит итога с null-актором (системное действие запуска).
    let (outcome, actor_id): (String, Option<String>) = sqlx::query_as(
        "SELECT outcome, actor_id FROM audit_log WHERE action = 'restore_apply' AND target_id = ?1",
    )
    .bind(&plan_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(outcome, "success");
    assert_eq!(actor_id, None);
    drop(database);

    // Запасные файлы убраны, рядом с БД только рабочие файлы.
    let mut leftovers = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("pre-restore"))
        .peekable();
    assert!(
        leftovers.peek().is_none(),
        "pre-restore leftovers: {leftovers:?}"
    );
}

#[tokio::test]
async fn startup_restore_rejects_corrupted_snapshot_and_keeps_database() {
    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("server.sqlite");
    let (database, backup_id, plan_id) = committed_plan(directory.path()).await;

    // Файл испорчен уже после подтверждённого плана — проверка при запуске
    // отклоняет восстановление, база остаётся нетронутой.
    std::fs::write(
        directory
            .path()
            .join("backups")
            .join(format!("{backup_id}.sqlite")),
        "corrupt snapshot",
    )
    .unwrap();
    database.close().await;
    assert!(!apply_pending_restore(&db_path).await.unwrap());

    let database = open_database(&db_path).await.unwrap();
    assert!(username_exists(&database, "После снимка").await);
    let (status, error_code): (String, Option<String>) = sqlx::query_as(
        "SELECT status, error_code FROM jobs WHERE kind = 'db_restore' AND slot = ?1",
    )
    .bind(&plan_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(status, "failed");
    assert_eq!(error_code.as_deref(), Some("RESTORE_APPLY_FAILED"));
    let outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM audit_log WHERE action = 'restore_apply' AND target_id = ?1",
    )
    .bind(&plan_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(outcome, "failure");
}

#[tokio::test]
async fn startup_restore_without_committed_plan_does_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("server.sqlite");
    let (database, router) = setup(directory.path()).await;
    drop(router);
    database.close().await;

    assert!(!apply_pending_restore(&db_path).await.unwrap());
    let database = open_database(&db_path).await.unwrap();
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE action = 'restore_apply'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(count, 0);
}
