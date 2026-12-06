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
    // Новая учётка в статусе принудительной ротации; вход и замена пароля
    // переводят её в 'active', как в tests/admin_accounts.rs.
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

#[tokio::test]
async fn job_routes_reject_anonymous_callers_and_plain_users() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let guest_id = create_user(&router, &token, "Гость").await;
    let guest = {
        let (status, created) = call_key(
            &router,
            Method::POST,
            "/v1/admin/users",
            Some(&token),
            Some(Uuid::new_v4()),
            Some(&json!({ "username": "Гостья", "role": "user" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let temporary = created["temporary_password"].as_str().unwrap();
        login(&router, "Гостья", temporary).await["access_token"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    let routes: Vec<(Method, String, Option<Value>)> = vec![
        (Method::GET, "/v1/admin/jobs".into(), None),
        (
            Method::POST,
            "/v1/admin/jobs".into(),
            Some(json!({ "kind": "daily_mix", "user_id": guest_id })),
        ),
        (
            Method::POST,
            format!("/v1/admin/jobs/{}/retry", Uuid::new_v4()),
            None,
        ),
        (Method::GET, "/v1/admin/schedule".into(), None),
        (
            Method::PUT,
            "/v1/admin/schedule".into(),
            Some(json!({
                "timezone": "UTC",
                "daily_local_time": "05:00",
                "backup_local_time": "03:00",
                "version": 1,
            })),
        ),
    ];
    for (method, path, body) in &routes {
        let key = Uuid::new_v4();
        assert_eq!(
            call_key(
                &router,
                method.clone(),
                path,
                None,
                Some(key),
                body.as_ref()
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
        assert_eq!(
            call_key(
                &router,
                method.clone(),
                path,
                Some(&guest),
                Some(key),
                body.as_ref()
            )
            .await
            .0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn enqueue_coalesces_by_kind_scope_and_slot() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let user_id = create_user(&router, &token, "Слушатель").await;

    let body = json!({ "kind": "daily_mix", "user_id": user_id });
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(first["kind"], "daily_mix");
    assert_eq!(first["scope"], user_id);
    assert_eq!(first["status"], "queued");
    assert_eq!(first["attempt"], 0);
    assert!(first["slot"].as_str().unwrap().len() >= 10);

    // Повтор с другим ключом не создаёт вторую задачу: естественный ключ
    // (kind, scope, slot) схлопывает очередь.
    let (status, second) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(first["id"], second["id"]);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 1);

    // Глобальная агрегация слушания живёт без пользователя.
    let (status, aggregate) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&json!({ "kind": "listening_aggregate" })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(aggregate["scope"], "global");

    // Ручной запуск taste refresh всегда целится в 'current'.
    let (status, taste) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&json!({ "kind": "taste_refresh", "user_id": user_id })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(taste["slot"], "current");
}

#[tokio::test]
async fn enqueue_replay_and_validation() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let user_id = create_user(&router, &token, "Слушатель").await;
    let body = json!({ "kind": "daily_mix", "user_id": user_id });

    let key = Uuid::new_v4();
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, replay) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(first, replay);

    // Тот же ключ с другим телом — конфликт, а не вторая задача.
    let (status, conflict) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(key),
        Some(&json!({ "kind": "weekly_releases", "user_id": user_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "IDEMPOTENCY_MISMATCH");

    // Валидация: без ключа, без пользователя, с пользователем у агрегата,
    // по несуществующему пользователю и с неизвестным видом.
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/admin/jobs",
            Some(&token),
            None,
            Some(&body),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for invalid in [
        json!({ "kind": "daily_mix" }),
        json!({ "kind": "listening_aggregate", "user_id": user_id }),
        json!({ "kind": "daily_mix", "user_id": Uuid::new_v4().to_string() }),
        json!({ "kind": "cosmic_scan", "user_id": user_id }),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::POST,
                "/v1/admin/jobs",
                Some(&token),
                Some(Uuid::new_v4()),
                Some(&invalid),
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "{invalid}"
        );
    }
}

#[tokio::test]
async fn list_filters_pages_and_rejects_bad_queries() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let user_id = create_user(&router, &token, "Слушатель").await;

    for kind in [
        "daily_mix",
        "weekly_releases",
        "thematic",
        "radio_seeds",
        "taste_refresh",
    ] {
        let (status, _) = call_key(
            &router,
            Method::POST,
            "/v1/admin/jobs",
            Some(&token),
            Some(Uuid::new_v4()),
            Some(&json!({ "kind": kind, "user_id": user_id })),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{kind}");
    }
    sqlx::query("UPDATE jobs SET status = 'succeeded', succeeded_at = 5 WHERE kind = 'thematic'")
        .execute(&database)
        .await
        .unwrap();

    let (status, page) = call_key(
        &router,
        Method::GET,
        "/v1/admin/jobs?limit=3",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 3);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();

    let (status, second) = call_key(
        &router,
        Method::GET,
        &format!("/v1/admin/jobs?limit=3&cursor={cursor}"),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["items"].as_array().unwrap().len(), 2);
    assert_eq!(second["has_more"], false);
    assert!(second.get("next_cursor").is_none());

    let ids: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["items"].as_array().unwrap())
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 5);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        5
    );

    let (status, filtered) = call_key(
        &router,
        Method::GET,
        "/v1/admin/jobs?status=succeeded",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = filtered["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["kind"], "thematic");
    assert_eq!(items[0]["status"], "succeeded");
    assert!(items[0].get("succeeded_at").is_some());
    assert!(items[0].get("last_started_at").is_none());

    for bad in [
        "/v1/admin/jobs?limit=0".to_owned(),
        "/v1/admin/jobs?limit=251".to_owned(),
        "/v1/admin/jobs?status=stalled".to_owned(),
        "/v1/admin/jobs?cursor=not-a-cursor".to_owned(),
    ] {
        assert_eq!(
            call_key(&router, Method::GET, &bad, Some(&token), None, None)
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
}

#[tokio::test]
async fn retry_requeues_jobs_and_reports_missing_ones() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let user_id = create_user(&router, &token, "Слушатель").await;

    let missing = Uuid::new_v4();
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/jobs/{missing}/retry"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "JOB_NOT_FOUND");

    let (status, created) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&json!({ "kind": "daily_mix", "user_id": user_id })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let job_id = created["id"].as_str().unwrap().to_owned();
    sqlx::query("UPDATE jobs SET status = 'failed', error_code = 'SNAPSHOT_PUBLISH_FAILED', attempt = 3 WHERE id = ?1")
        .bind(&job_id)
        .execute(&database)
        .await
        .unwrap();

    let key = Uuid::new_v4();
    let (status, retried) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/jobs/{job_id}/retry"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(retried["status"], "queued");
    assert_eq!(retried["attempt"], 0);
    assert!(retried.get("error_code").is_none());

    let (status, replay) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/jobs/{job_id}/retry"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(retried, replay);

    // Ручной rerun поднимает fence: исполнитель старой попытки теряет право
    // финализировать задачу (docs/SCHEDULER.md).
    let (fence, status): (i64, String) =
        sqlx::query_as("SELECT fence, status FROM jobs WHERE id = ?1")
            .bind(&job_id)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!((fence, status.as_str()), (1, "queued"));
}

#[tokio::test]
async fn schedule_round_trip_and_version_conflict() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;

    let (status, seeded) = call_key(
        &router,
        Method::GET,
        "/v1/admin/schedule",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(seeded["timezone"], "UTC");
    assert_eq!(seeded["daily_local_time"], "05:00");
    assert_eq!(seeded["backup_local_time"], "03:00");
    assert_eq!(seeded["version"], 1);

    let update = json!({
        "timezone": "Europe/Berlin",
        "daily_local_time": "04:30",
        "backup_local_time": "02:15",
        "version": 1,
    });
    let key = Uuid::new_v4();
    let (status, updated) = call_key(
        &router,
        Method::PUT,
        "/v1/admin/schedule",
        Some(&token),
        Some(key),
        Some(&update),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["version"], 2);
    assert_eq!(updated["timezone"], "Europe/Berlin");

    let (status, replay) = call_key(
        &router,
        Method::PUT,
        "/v1/admin/schedule",
        Some(&token),
        Some(key),
        Some(&update),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated, replay);

    // Устаревшая версия — конфликт, админ обязан перечитать конфигурацию.
    let (status, conflict) = call_key(
        &router,
        Method::PUT,
        "/v1/admin/schedule",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&update),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "SYNC_CONFLICT");

    for invalid in [
        json!({ "timezone": "UTC", "daily_local_time": "24:00", "backup_local_time": "03:00", "version": 2 }),
        json!({ "timezone": "Bad Zone", "daily_local_time": "05:00", "backup_local_time": "03:00", "version": 2 }),
        json!({ "timezone": "UTC", "daily_local_time": "5:0", "backup_local_time": "3:00", "version": 2 }),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::PUT,
                "/v1/admin/schedule",
                Some(&token),
                Some(Uuid::new_v4()),
                Some(&invalid),
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "{invalid}"
        );
    }
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            "/v1/admin/schedule",
            Some(&token),
            None,
            Some(&update),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}
