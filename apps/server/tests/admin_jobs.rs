#[path = "support/desktop_fixture.rs"]
mod desktop_fixture;
#[path = "support/empty_database.rs"]
mod empty_database;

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
    let database = empty_database::create(path).await;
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
    call_with_header(app, method, path, token, key, body, None).await
}

async fn call_with_header(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
    custom: Option<(&str, &str)>,
) -> (StatusCode, Value) {
    call_with_headers(app, method, path, token, key, body, custom.as_slice()).await
}

async fn call_with_headers(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
    custom: &[(&str, &str)],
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
    for &(name, value) in custom {
        request = request.header(name, value);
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

async fn paired_node(
    router: &Router,
    owner: &str,
    node: Uuid,
    endpoint: &str,
    role: Option<&str>,
    display_name: Option<&str>,
) -> String {
    let mut pairing = json!({"node_id": node, "endpoint": endpoint});
    if let Some(role) = role {
        pairing["role"] = json!(role);
    }
    if let Some(display_name) = display_name {
        pairing["display_name"] = json!(display_name);
    }
    let (status, token) = call_key(
        router,
        Method::POST,
        "/v1/admin/storage/pairings",
        Some(owner),
        Some(Uuid::new_v4()),
        Some(&pairing),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, paired) = call_key(
        router,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&json!({"node_id": node, "token": token["token"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    paired["credential"].as_str().unwrap().to_owned()
}

async fn beat(
    router: &Router,
    credential: &str,
    generation: i64,
    capabilities: Option<Value>,
) -> StatusCode {
    let mut body = json!({
        "generation": generation, "disk_total_bytes": 10000, "disk_free_bytes": 9000
    });
    if let Some(capabilities) = capabilities {
        body["capabilities"] = capabilities;
    }
    call_key(
        router,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(credential),
        None,
        Some(&body),
    )
    .await
    .0
}

async fn policy(database: &SqlitePool, revision: i64, max_concurrent_jobs: i64) {
    sqlx::query(
        "UPDATE storage_policy
         SET auto_fill_enabled = 1, revision = ?, max_concurrent_jobs = ?",
    )
    .bind(revision)
    .bind(max_concurrent_jobs)
    .execute(database)
    .await
    .unwrap();
}

async fn queue_audio_job(database: &SqlitePool, id: &str, recording: &str, provider: &str) {
    // recording_sources enforces UNIQUE(provider, external_key), so derive a
    // valid key per recording instead of reusing one fixed value.
    let external_key: String = recording
        .chars()
        .take(11)
        .chain(std::iter::repeat('x'))
        .take(11)
        .collect();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES ('{recording}', '{recording}', '{recording}', 'studio', 0, 1);
         INSERT INTO recording_sources (id,recording_id,provider,external_key)
         VALUES ('src-{recording}', '{recording}', '{provider}', '{external_key}');
         INSERT INTO storage_manual_requests VALUES ('{recording}', 0);
         INSERT INTO storage_jobs (id,recording_id,kind,created_at)
         VALUES ('{id}', '{recording}', 'audio', 0);"
    )))
    .execute(database)
    .await
    .unwrap();
}

fn worker_capabilities() -> Value {
    serde_json::from_str(
        r#"{"ffmpeg":true,"ffprobe":true,"ytdlp":true,"flacora":false,"sources":["youtube"]}"#,
    )
    .unwrap()
}

#[path = "admin_jobs/enqueue.rs"]
mod enqueue;

#[path = "admin_jobs/management.rs"]
mod management;

#[path = "admin_jobs/storage_policy.rs"]
mod storage_policy;

#[path = "admin_jobs/storage_nodes.rs"]
mod storage_nodes;

#[path = "admin_jobs/storage_workers.rs"]
mod storage_workers;

#[path = "admin_jobs/storage_downloads.rs"]
mod storage_downloads;

#[path = "admin_jobs/storage_queue.rs"]
mod storage_queue;

#[path = "admin_jobs/storage_presence.rs"]
mod storage_presence;

#[path = "admin_jobs/storage_batches.rs"]
mod storage_batches;

#[path = "admin_jobs/storage_read.rs"]
mod storage_read;

#[path = "admin_jobs/storage_completion.rs"]
mod storage_completion;

#[path = "admin_jobs/storage_delete.rs"]
mod storage_delete;

#[path = "admin_jobs/storage_diagnostics.rs"]
mod storage_diagnostics;
#[path = "admin_jobs/storage_fallback.rs"]
mod storage_fallback;
#[path = "admin_jobs/storage_local_import.rs"]
mod storage_local_import;

#[path = "admin_jobs/source_statistics.rs"]
mod source_statistics;

#[path = "admin_jobs/storage_acquisition.rs"]
mod storage_acquisition;

const REC_SETTINGS: &str = "/v1/admin/recommendation-settings";

#[tokio::test]
async fn recommendation_settings_are_admin_only_even_through_direct_requests() {
    let home = tempfile::tempdir().unwrap();
    let (_database, router) = setup(home.path()).await;
    let owner = owner_token(&router).await;
    create_user(&router, &owner, "Listener").await;
    let member = login(&router, "Listener", "a replacement synthetic password").await;
    let token = member["access_token"].as_str().unwrap();
    for (method, body) in [
        (Method::GET, None),
        (Method::PUT, Some(json!({"action":"reset","version":1}))),
    ] {
        let (status, _) = call_key(
            &router,
            method.clone(),
            REC_SETTINGS,
            Some(token),
            Some(Uuid::new_v4()),
            body.as_ref(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call_key(
            &router,
            method,
            REC_SETTINGS,
            None,
            Some(Uuid::new_v4()),
            body.as_ref(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn recommendation_schedule_reports_and_uses_host_zone_unless_explicitly_overridden() {
    use jiff::{tz::TimeZone, Timestamp};

    let home = tempfile::tempdir().unwrap();
    let (db, router) = setup(home.path()).await;
    let owner = owner_token(&router).await;
    let system = TimeZone::try_system().ok();
    let expected = system
        .as_ref()
        .and_then(TimeZone::iana_name)
        .unwrap_or("UTC");
    let fetch = || call_key(&router, Method::GET, REC_SETTINGS, Some(&owner), None, None);
    let (status, inherited) = fetch().await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(inherited["server_timezone"], expected);
    let assert_local_mix_time = |result: &Value, zone: &TimeZone| {
        let next: Timestamp = result["timing"]["daily_mix"]["next_due"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(zone.to_datetime(next).time(), "05:00".parse().unwrap());
    };
    assert_local_mix_time(&inherited, &TimeZone::get(expected).unwrap());

    sqlx::query("UPDATE schedule_config SET timezone='UTC',version=2 WHERE id=1")
        .execute(&db)
        .await
        .unwrap();
    let (status, explicit) = fetch().await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(explicit["server_timezone"], "UTC");
    assert_local_mix_time(&explicit, &TimeZone::UTC);
}

#[tokio::test]
async fn recommendation_settings_validate_version_persist_and_reset_without_queueing() {
    let home = tempfile::tempdir().unwrap();
    let (db, router) = setup(home.path()).await;
    let owner = owner_token(&router).await;
    let (status, overview) =
        call_key(&router, Method::GET, REC_SETTINGS, Some(&owner), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overview["config"]["rules"].as_array().unwrap().len(), 9);
    assert_eq!(overview["config"]["dispatch"]["max_concurrent"], 1);
    assert_eq!(overview["config"]["generation"], Value::Null);
    let count = || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs").fetch_one(&db);
    let before = count().await.unwrap();
    let mut input =
        json!({"action":"save","version":overview["version"],"config":overview["config"]});
    let mut invalid = input.clone();
    invalid["config"]["rules"][1]["local_time"] = json!("25:01");
    let send = |body, key| {
        call_key(
            &router,
            Method::PUT,
            REC_SETTINGS,
            Some(&owner),
            Some(key),
            Some(body),
        )
    };
    assert_eq!(
        send(&invalid, Uuid::new_v4()).await.0,
        StatusCode::BAD_REQUEST
    );
    input["config"]["rules"][1]["local_time"] = json!("02:30");
    input["config"]["rules"][1]["timezone"] = json!("America/New_York");
    input["config"]["freshness"]["artist"] = json!(5);
    input["config"]["generation"] = overview["effective_generation"].clone();
    input["config"]["generation"]["radio_size"] = json!(18);
    let key = Uuid::new_v4();
    let other = Uuid::new_v4();
    let (left, right) = tokio::join!(send(&input, key), send(&input, other));
    assert!(matches!(
        (left.0, right.0),
        (StatusCode::OK, StatusCode::CONFLICT) | (StatusCode::CONFLICT, StatusCode::OK)
    ));
    let (winning_key, expected) = if left.0 == StatusCode::OK {
        (key, left)
    } else {
        (other, right)
    };
    assert_eq!(send(&input, winning_key).await, expected);
    assert_eq!(count().await.unwrap(), before);
    drop(router);
    let reopened = open_database(&home.path().join("server.sqlite"))
        .await
        .unwrap();
    let router = auth_router(reopened.clone(), &home.path().join("test-signing-key"))
        .await
        .unwrap();
    let router = desktop_fixture::with_operator(router, reopened.clone());
    let owner = owner_token(&router).await;
    let (_, after) = call_key(&router, Method::GET, REC_SETTINGS, Some(&owner), None, None).await;
    assert_eq!(after["version"], 2);
    assert_eq!(after["config"]["freshness"]["artist"], 5);
    assert_eq!(after["config"]["rules"][1]["timezone"], "America/New_York");
    assert_eq!(after["effective_generation"]["radio_size"], 18);
    assert!(after["timing"]["daily_mix"]["next_due"]
        .as_str()
        .unwrap()
        .ends_with('Z'));
    let reset = json!({"action":"reset","version":2});
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            REC_SETTINGS,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&reset)
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, reset) = call_key(&router, Method::GET, REC_SETTINGS, Some(&owner), None, None).await;
    assert_eq!(reset["version"], 3);
    assert_eq!(reset["config"]["freshness"]["artist"], 3);
    assert_eq!(reset["config"]["rules"][1]["timezone"], Value::Null);
    assert_eq!(reset["config"]["generation"], Value::Null);
    assert_eq!(count().await.unwrap(), before);
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action IN ('update_recommendation_settings','reset_recommendation_settings')")
        .fetch_one(&reopened).await.unwrap();
    assert_eq!(audit, 2);
}

#[path = "admin_jobs/recommendation_manual.rs"]
mod recommendation_manual;

#[path = "admin_jobs/recommendation_diagnostics.rs"]
mod recommendation_diagnostics;

#[path = "admin_jobs/source_policy.rs"]
mod source_policy;

#[path = "admin_jobs/artwork_override.rs"]
mod artwork_override;
#[path = "admin_jobs/background_artwork.rs"]
mod background_artwork;
#[path = "admin_jobs/recording_metadata.rs"]
mod recording_metadata;

#[path = "admin_jobs/storage_download_status.rs"]
mod storage_download_status;
#[path = "admin_jobs/storage_online_cache.rs"]
mod storage_online_cache;
#[path = "admin_jobs/storage_recovery.rs"]
mod storage_recovery;
