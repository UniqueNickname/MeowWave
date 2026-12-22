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
    call_from(app, "127.0.0.1:1234", method, path, token, body).await
}

async fn call_from(
    app: &Router,
    source: &str,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo(source.parse::<SocketAddr>().unwrap()));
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
async fn rename_preserves_account_and_legacy_device_identity() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let installation = Uuid::new_v4();
    let origin = "http://127.0.0.1:8787/";
    let derive = |key: &str| Uuid::new_v5(&installation, format!("{origin}\0{key}").as_bytes());
    let legacy = derive("владелец");
    let (_, owner) = login(&router, "Владелец", PASSWORD, legacy).await;
    let token = owner["access_token"].as_str().unwrap();
    let (id, password_hash): (String, String) =
        sqlx::query_as("SELECT id,password_hash FROM users")
            .fetch_one(&database)
            .await
            .unwrap();
    sqlx::query("INSERT INTO users(id,username,username_key,password_hash,role,status,version,created_at,updated_at) VALUES(?,?,?,?, 'user','active',1,0,0)")
        .bind(Uuid::new_v4().to_string()).bind("Existing").bind("existing").bind(&password_hash)
        .execute(&database).await.unwrap();
    let path = "/v1/me/username";
    let rename = |name: &str, password: &str| json!({"username":name,"current_password":password});
    for (name, password, expected, code) in [
        (
            "Existing",
            PASSWORD,
            StatusCode::CONFLICT,
            "AUTH_USERNAME_TAKEN",
        ),
        (
            " New ",
            PASSWORD,
            StatusCode::BAD_REQUEST,
            "VALIDATION_FAILED",
        ),
        (
            "New",
            "synthetic incorrect password",
            StatusCode::UNAUTHORIZED,
            "AUTH_INVALID_CREDENTIALS",
        ),
    ] {
        let (status, reply) = call(
            &router,
            Method::POST,
            path,
            Some(token),
            Some(&rename(name, password)),
        )
        .await;
        assert_eq!(status, expected);
        assert_eq!(reply["code"], code);
    }
    let (status, reply) = call(
        &router,
        Method::POST,
        path,
        Some(token),
        Some(&rename("新しい名前", PASSWORD)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["username"], "新しい名前");
    assert_eq!(reply["id"], id);
    assert_eq!(reply["role"], "admin");
    assert_eq!(reply["version"], 2);
    assert_eq!(
        call(&router, Method::GET, "/v1/me", Some(token), None)
            .await
            .1["username"],
        "新しい名前"
    );
    assert_eq!(
        login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, new) = call_from(&router, "127.0.0.2:1234", Method::POST, "/v1/auth/login", None, Some(&json!({
        "username":"新しい名前","password":PASSWORD,
        "device":{"id":derive("新しい名前"),"name":"Smoke laptop","platform":"windows","installation_id":installation,"origin":origin}
    }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(new["device_id"], legacy.to_string());
    assert_eq!(new["user"]["id"], id);
    let (devices,): (i64,) = sqlx::query_as("SELECT count(*) FROM devices WHERE user_id=?")
        .bind(&id)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(devices, 1);
    let (audit,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM audit_log WHERE action='username_change' AND target_id=?",
    )
    .bind(&id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audit, 1);
    // Another account may reuse the old login without taking over the
    // owner's device. A repeated login must keep that separate device too.
    let other = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO users(id,username,username_key,password_hash,role,status,version,created_at,updated_at) VALUES(?,?,?,?, 'user','active',1,0,0)")
        .bind(&other).bind("Владелец").bind("владелец").bind(&password_hash)
        .execute(&database).await.unwrap();
    let reused = json!({
        "username":"Владелец","password":PASSWORD,
        "device":{"id":legacy,"name":"Smoke laptop","platform":"windows","installation_id":installation,"origin":origin}
    });
    let (status, foreign) = call_from(
        &router,
        "127.0.0.2:1234",
        Method::POST,
        "/v1/auth/login",
        None,
        Some(&reused),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(foreign["user"]["id"], other);
    assert_ne!(foreign["device_id"], legacy.to_string());
    let (status, again) = call_from(
        &router,
        "127.0.0.2:1234",
        Method::POST,
        "/v1/auth/login",
        None,
        Some(&reused),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(foreign["device_id"], again["device_id"]);
}

#[tokio::test]
async fn username_change_requires_active_account_and_password() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = owner["access_token"].as_str().unwrap();
    let body = json!({"username":"New", "current_password": PASSWORD});
    assert_eq!(
        call(&router, Method::POST, "/v1/me/username", None, Some(&body))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    sqlx::query("UPDATE users SET status='must_change_password'")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        call(
            &router,
            Method::POST,
            "/v1/me/username",
            Some(token),
            Some(&body)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
}
