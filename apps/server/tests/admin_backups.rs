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

#[tokio::test]
async fn backup_routes_reject_anonymous_callers_and_plain_users() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    create_user(&router, &token, "Гость").await;
    let guest = login(&router, "Гость", "a replacement synthetic password").await;
    let guest = guest["access_token"].as_str().unwrap().to_owned();

    let routes: Vec<(Method, String)> = vec![
        (Method::GET, "/v1/admin/backups".into()),
        (Method::POST, "/v1/admin/backups".into()),
        (
            Method::POST,
            format!("/v1/admin/backups/{}/restore-plan", Uuid::new_v4()),
        ),
        (
            Method::POST,
            format!("/v1/admin/restore-plans/{}/commit", Uuid::new_v4()),
        ),
    ];
    for (method, path) in &routes {
        let key = Uuid::new_v4();
        assert_eq!(
            call_key(&router, method.clone(), path, None, Some(key), None)
                .await
                .0,
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
        assert_eq!(
            call_key(&router, method.clone(), path, Some(&guest), Some(key), None)
                .await
                .0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn create_backup_queues_worker_job_and_replays_same_key() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;

    let key = Uuid::new_v4();
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let backup_id = first["id"].as_str().unwrap().to_owned();
    assert_eq!(first["state"], "queued");
    assert!(first["schema_version"].as_i64().unwrap() >= 33);
    assert!(first.get("size_bytes").is_none());
    assert!(first.get("sha256").is_none());
    assert!(first["created_at"].as_str().unwrap().ends_with('Z'));

    // Снимок исполняет очередь jobs: одна задача backup_create на снимок.
    let (job_kind, job_slot): (String, String) =
        sqlx::query_as("SELECT kind, slot FROM jobs WHERE scope = 'global'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(
        (job_kind.as_str(), job_slot.as_str()),
        ("backup_create", backup_id.as_str())
    );

    let (status, replay) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(first, replay);

    // Другой ключ — новое намерение и новый снимок.
    let (status, second) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_ne!(first["id"], second["id"]);

    let (status, page) = call_key(
        &router,
        Method::GET,
        "/v1/admin/backups",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["has_more"], false);
}

#[tokio::test]
async fn list_backups_pages_and_rejects_bad_queries() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    for id in 0..3 {
        sqlx::query(
            "INSERT INTO backups (id, created_at, state, schema_version, filename)
             VALUES (?1, ?2, 'queued', 1, ?3)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(id)
        .bind(format!("{id}.sqlite"))
        .execute(&database)
        .await
        .unwrap();
    }

    let (status, page) = call_key(
        &router,
        Method::GET,
        "/v1/admin/backups?limit=2",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();

    let (status, second) = call_key(
        &router,
        Method::GET,
        &format!("/v1/admin/backups?limit=2&cursor={cursor}"),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    assert_eq!(second["has_more"], false);

    let ids: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["items"].as_array().unwrap())
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        3
    );

    for bad in [
        "/v1/admin/backups?limit=0",
        "/v1/admin/backups?limit=251",
        "/v1/admin/backups?cursor=not-a-cursor",
    ] {
        assert_eq!(
            call_key(&router, Method::GET, bad, Some(&token), None, None)
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
}

#[tokio::test]
async fn restore_plan_previews_a_verified_backup_then_commit_queues_job() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;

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
    finish_backup(&database, directory.path(), &backup_id).await;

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
    assert_eq!(plan["backup_id"], backup_id);
    assert!(plan["expires_at"].as_str().unwrap().ends_with('Z'));
    assert!(plan["schema_version"].as_i64().unwrap() >= 33);
    assert!(plan["summary"].as_str().unwrap().contains("users="));

    let key = Uuid::new_v4();
    let (status, job) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(job["kind"], "db_restore");
    assert_eq!(job["scope"], "global");
    assert_eq!(job["slot"], plan_id);
    assert_eq!(job["status"], "queued");

    // Повтор ключа — тот же ответ; новый ключ по подтверждённому плану
    // возвращает ту же задачу, дубликаты в очередь не попадают.
    let (status, replay) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(job, replay);
    let (status, again) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(job["id"], again["id"]);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE kind = 'db_restore'")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn restore_plan_rejects_missing_corrupt_and_expired_cases() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;

    // Снимка нет — 404.
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{}/restore-plan", Uuid::new_v4()),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "BACKUP_NOT_FOUND");

    // Снимок ещё не ready — восстанавливать нечего.
    let (status, queued) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let queued_id = queued["id"].as_str().unwrap().to_owned();
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{queued_id}/restore-plan"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "BACKUP_NOT_RESTORABLE");

    // Файл не совпадает с digest из строки backups — preview отказывает.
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
    finish_backup(&database, directory.path(), &backup_id).await;
    std::fs::write(
        directory
            .path()
            .join("backups")
            .join(format!("{backup_id}.sqlite")),
        "corrupt snapshot",
    )
    .unwrap();
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{backup_id}/restore-plan"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "BACKUP_NOT_RESTORABLE");

    // Плана нет — 404; просроченный план — 409.
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{}/commit", Uuid::new_v4()),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "RESTORE_PLAN_NOT_FOUND");

    // План для plan_backup создаётся, но к моменту commit уже просрочен.
    let (status, plan_backup) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let plan_backup_id = plan_backup["id"].as_str().unwrap().to_owned();
    finish_backup(&database, directory.path(), &plan_backup_id).await;
    let (status, plan) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{plan_backup_id}/restore-plan"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let plan_id = plan["id"].as_str().unwrap().to_owned();
    sqlx::query("UPDATE restore_plans SET expires_at = 1 WHERE id = ?1")
        .bind(&plan_id)
        .execute(&database)
        .await
        .unwrap();
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "RESTORE_PLAN_EXPIRED");
}
