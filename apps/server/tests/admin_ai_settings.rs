#[path = "support/desktop_fixture.rs"]
mod desktop_fixture;

use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    routing::post,
    Json, Router,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "a synthetic owner password";
const AI_SETTINGS: &str = "/v1/admin/ai-settings";
const CONNECTION_CHECK: &str = "/v1/admin/ai-settings/connection-check";

async fn setup(path: &Path) -> Router {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "Владелец", PASSWORD)
        .await
        .unwrap();
    let router = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    desktop_fixture::with_operator(router, database)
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

async fn owner_token(router: &Router) -> String {
    let (status, body) = call_key(
        router,
        Method::POST,
        "/v1/auth/login",
        None,
        None,
        Some(&json!({
            "username": "Владелец",
            "password": PASSWORD,
            "device": { "id": Uuid::new_v4(), "name": "Smoke laptop", "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body["access_token"].as_str().unwrap().to_owned()
}

/// A loopback OpenAI-compatible endpoint: the reply is scriptable per test.
async fn spawn_openai(content: &'static str) -> SocketAddr {
    let app =
        Router::new().route(
            "/v1/chat/completions",
            post(move || async move {
                Json(json!({ "choices": [{ "message": { "content": content } }] }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
}

#[tokio::test]
async fn ai_settings_are_admin_only_even_through_direct_requests() {
    let home = tempfile::tempdir().unwrap();
    let router = setup(home.path()).await;
    let owner = owner_token(&router).await;
    let (status, body) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({ "username": "Listener", "role": "user" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let temporary = body["temporary_password"].as_str().unwrap();
    let (status, session) = call_key(
        &router,
        Method::POST,
        "/v1/auth/login",
        None,
        None,
        Some(&json!({
            "username": "Listener",
            "password": temporary,
            "device": { "id": Uuid::new_v4(), "name": "Smoke laptop", "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/auth/password",
        Some(session["access_token"].as_str().unwrap()),
        None,
        Some(&json!({
            "current_password": temporary,
            "new_password": "a replacement synthetic password",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let member = call_key(
        &router,
        Method::POST,
        "/v1/auth/login",
        None,
        None,
        Some(&json!({
            "username": "Listener",
            "password": "a replacement synthetic password",
            "device": { "id": Uuid::new_v4(), "name": "Smoke laptop", "platform": "windows" }
        })),
    )
    .await;
    let token = member.1["access_token"].as_str().unwrap();
    for (method, path, body) in [
        (Method::GET, AI_SETTINGS, None),
        (
            Method::PUT,
            AI_SETTINGS,
            Some(json!({"action":"reset","version":1})),
        ),
        (
            Method::POST,
            CONNECTION_CHECK,
            Some(json!({"enabled":false})),
        ),
    ] {
        let (status, _) = call_key(
            &router,
            method.clone(),
            path,
            Some(token),
            Some(Uuid::new_v4()),
            body.as_ref(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call_key(
            &router,
            method,
            path,
            None,
            Some(Uuid::new_v4()),
            body.as_ref(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn ai_settings_validate_mask_persist_and_reset() {
    let home = tempfile::tempdir().unwrap();
    let router = setup(home.path()).await;
    let owner = owner_token(&router).await;
    let (status, overview) =
        call_key(&router, Method::GET, AI_SETTINGS, Some(&owner), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overview["version"], 1);
    assert_eq!(
        overview["config"],
        json!({
            "enabled": false, "base_url": null, "api_key": null, "model": null,
        })
    );
    let save = json!({"action":"save","version":1,"config":{
        "enabled": true, "base_url": "http://127.0.0.1:9/v1",
        "api_key": "sk-secret-9999", "model": "qwen3"
    }});
    let (status, saved) = call_key(
        &router,
        Method::PUT,
        AI_SETTINGS,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&save),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved, json!({ "version": 2 }));
    let (status, overview) =
        call_key(&router, Method::GET, AI_SETTINGS, Some(&owner), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overview["version"], 2);
    assert_eq!(
        overview["config"],
        json!({
            "enabled": true, "base_url": "http://127.0.0.1:9/v1",
            "api_key": "••••9999", "model": "qwen3",
        })
    );
    assert!(!overview.to_string().contains("sk-secret-9999"));
    let db = open_database(&home.path().join("server.sqlite"))
        .await
        .unwrap();
    let key: String = sqlx::query_scalar("SELECT api_key FROM ai_settings")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(key.starts_with("sealed:v1:") && !key.contains("sk-secret"));
    let moved = json!({"enabled":true,"model":"qwen3","api_key":"••••9999","base_url":"http://127.0.0.1:3273/v1"});
    for (method, path, body) in [
        (Method::POST, CONNECTION_CHECK, moved.clone()),
        (
            Method::PUT,
            AI_SETTINGS,
            json!({"action":"save","version":2,"config":moved}),
        ),
    ] {
        let (status, _) = call_key(
            &router,
            method,
            path,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    // The masked key is echoed back unchanged: the stored key survives.
    let echo = json!({"action":"save","version":2,"config":{
        "enabled": true, "base_url": "http://127.0.0.1:9/v1",
        "api_key": "••••9999", "model": "qwen3-4b"
    }});
    let (status, saved) = call_key(
        &router,
        Method::PUT,
        AI_SETTINGS,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&echo),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved, json!({ "version": 3 }));
    let (_, overview) = call_key(&router, Method::GET, AI_SETTINGS, Some(&owner), None, None).await;
    assert_eq!(overview["config"]["api_key"], "••••9999");
    assert_eq!(overview["config"]["model"], "qwen3-4b");
    // A stale version conflicts, an invalid URL fails validation.
    let (status, _) = call_key(
        &router,
        Method::PUT,
        AI_SETTINGS,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&save),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call_key(
        &router,
        Method::PUT,
        AI_SETTINGS,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"action":"save","version":3,"config":{
            "enabled": true, "base_url": "ftp://example.com", "api_key": null, "model": "test-model"
        }})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call_key(&router,Method::PUT,AI_SETTINGS,Some(&owner),Some(Uuid::new_v4()),
        Some(&json!({"action":"save","version":3,"config":{"enabled":true,"base_url":"http://127.0.0.1:3273/v1","api_key":null,"model":null}}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call_key(
        &router,
        Method::PUT,
        AI_SETTINGS,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"action":"reset","version":3})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, overview) = call_key(&router, Method::GET, AI_SETTINGS, Some(&owner), None, None).await;
    assert_eq!(overview["version"], 4);
    assert_eq!(
        overview["config"],
        json!({
            "enabled": false, "base_url": null, "api_key": null, "model": null,
        })
    );
}

#[tokio::test]
async fn ai_settings_replay_the_same_idempotency_key_without_writing_twice() {
    let home = tempfile::tempdir().unwrap();
    let router = setup(home.path()).await;
    let owner = owner_token(&router).await;
    let key = Uuid::new_v4();
    let save = json!({"action":"save","version":1,"config":{
        "enabled": true, "base_url": null, "api_key": null, "model": "local-model"
    }});
    let (status, first) = call_key(
        &router,
        Method::PUT,
        AI_SETTINGS,
        Some(&owner),
        Some(key),
        Some(&save),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first, json!({ "version": 2 }));
    let (status, second) = call_key(
        &router,
        Method::PUT,
        AI_SETTINGS,
        Some(&owner),
        Some(key),
        Some(&save),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second, json!({ "version": 2 }));
    let (_, overview) = call_key(&router, Method::GET, AI_SETTINGS, Some(&owner), None, None).await;
    assert_eq!(overview["version"], 2);
}

#[tokio::test]
async fn connection_check_proves_a_real_structured_generation() {
    let home = tempfile::tempdir().unwrap();
    let router = setup(home.path()).await;
    let owner = owner_token(&router).await;
    let addr = spawn_openai(r#"{ "ok": true }"#).await;
    let config = json!({
        "enabled": true, "base_url": format!("http://{addr}/v1"),
        "api_key": "sk-test", "model": "local-model"
    });
    let (status, checked) = call_key(
        &router,
        Method::POST,
        CONNECTION_CHECK,
        Some(&owner),
        None,
        Some(&config),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(checked["ok"], true);
    assert!(checked["latency_ms"].as_u64().is_some());
    // The verdict must deserialize exactly: prose is not a structured reply.
    let addr = spawn_openai("sure, everything is fine").await;
    let (status, checked) = call_key(
        &router,
        Method::POST,
        CONNECTION_CHECK,
        Some(&owner),
        None,
        Some(&json!({
            "enabled": true, "base_url": format!("http://{addr}/v1"),
            "api_key": null, "model": "local-model"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        checked,
        json!({ "ok": false, "reason": "invalid response" })
    );
}
