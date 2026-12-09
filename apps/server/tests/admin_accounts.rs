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
    call_key(app, method, path, token, None, body).await
}

async fn call_key(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    call_key_from(
        app,
        method,
        path,
        token,
        key,
        body,
        "127.0.0.1:1234".parse::<SocketAddr>().unwrap(),
    )
    .await
}

// The login limiter keys on the source address, so tests that need more than
// five attempts reuse other loopback addresses.
async fn call_key_from(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<Uuid>,
    body: Option<&Value>,
    peer: SocketAddr,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo(peer));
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

async fn login(
    router: &Router,
    name: &str,
    password: &str,
    device_id: Uuid,
) -> (StatusCode, Value) {
    login_from(router, name, password, device_id, "127.0.0.1:1234").await
}

async fn login_from(
    router: &Router,
    name: &str,
    password: &str,
    device_id: Uuid,
    peer: &str,
) -> (StatusCode, Value) {
    call_key_from(
        router,
        Method::POST,
        "/v1/auth/login",
        None,
        None,
        Some(&json!({
            "username": name,
            "password": password,
            "device": { "id": device_id, "name": "Smoke laptop", "platform": "windows" }
        })),
        peer.parse::<SocketAddr>().unwrap(),
    )
    .await
}

async fn create(router: &Router, token: &str, username: &str, role: &str) -> (StatusCode, Value) {
    call_key(
        router,
        Method::POST,
        "/v1/admin/users",
        Some(token),
        Some(Uuid::new_v4()),
        Some(&json!({ "username": username, "role": role })),
    )
    .await
}

// Activates a freshly issued account: sign in with the temporary password and
// replace it, which clears the forced-rotation status.
async fn activate(router: &Router, username: &str, temporary: &str) -> String {
    let (status, session) = login(router, username, temporary, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::OK);
    let token = session["access_token"].as_str().unwrap().to_owned();
    let (status, _) = call(
        router,
        Method::POST,
        "/v1/auth/password",
        Some(&token),
        Some(&json!({
            "current_password": temporary,
            "new_password": REPLACEMENT,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    token
}

#[tokio::test]
async fn admin_routes_reject_anonymous_callers_and_plain_users() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let (status, created) = create(&router, owner_token, "Гость", "user").await;
    assert_eq!(status, StatusCode::CREATED);
    let guest_id = created["user"]["id"].as_str().unwrap().to_owned();
    let temporary = created["temporary_password"].as_str().unwrap();
    let (_, guest) = login(&router, "Гость", temporary, Uuid::new_v4()).await;
    let guest_token = guest["access_token"].as_str().unwrap();

    let routes: Vec<(Method, String, Option<Value>)> = vec![
        (Method::GET, "/v1/admin/status".into(), None),
        (Method::GET, "/v1/admin/users".into(), None),
        (
            Method::POST,
            "/v1/admin/users".into(),
            Some(json!({ "username": "Кто-то", "role": "user" })),
        ),
        (
            Method::PATCH,
            format!("/v1/admin/users/{guest_id}"),
            Some(json!({ "status": "blocked", "version": 1 })),
        ),
        (
            Method::POST,
            format!("/v1/admin/users/{guest_id}/password-reset"),
            None,
        ),
        (
            Method::GET,
            format!("/v1/admin/users/{guest_id}/devices"),
            None,
        ),
        (
            Method::DELETE,
            format!("/v1/admin/users/{guest_id}/devices/{}", Uuid::new_v4()),
            None,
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
                Some(guest_token),
                Some(key),
                body.as_ref()
            )
            .await
            .0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }

    // The account in the forced-rotation status is not an administrator either.
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/admin/status",
            Some(guest_token),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, body) = call(
        &router,
        Method::GET,
        "/v1/admin/status",
        Some(owner_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["database_bytes"].as_i64().unwrap() > 0);
    assert!(body["schema_version"].as_i64().unwrap() >= 29);
    assert!(body["jobs_running"].as_i64().unwrap() >= 0);
    assert!(body["disk_free_bytes"].as_i64().unwrap() > 0);
    assert!(!body["build_version"].as_str().unwrap().is_empty());
    let mut status_keys: Vec<String> = body.as_object().unwrap().keys().cloned().collect();
    status_keys.sort();
    assert_eq!(
        status_keys,
        [
            "build_version",
            "database_bytes",
            "disk_free_bytes",
            "jobs_running",
            "schema_version"
        ]
    );
}

#[tokio::test]
async fn admin_creates_an_account_with_a_single_use_temporary_password() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();

    // The key is mandatory and the body stays strict.
    assert_eq!(
        call(
            &router,
            Method::POST,
            "/v1/admin/users",
            Some(owner_token),
            Some(&json!({ "username": "Гость", "role": "user" }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for body in [
        json!({ "username": "Гость" }),
        json!({ "username": "Гость", "role": "user", "status": "active" }),
        json!({ "username": " Гость", "role": "user" }),
        json!({ "username": "Гость", "role": "owner" }),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::POST,
                "/v1/admin/users",
                Some(owner_token),
                Some(Uuid::new_v4()),
                Some(&body)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "{body}"
        );
    }

    let key = Uuid::new_v4();
    let body = json!({ "username": "Гость", "role": "user" });
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(owner_token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(first["user"]["username"], "Гость");
    assert_eq!(first["user"]["role"], "user");
    assert_eq!(first["user"]["status"], "must_change_password");
    assert_eq!(first["user"]["version"], 1);
    assert!(first["user"].get("password_hash").is_none());
    let temporary = first["temporary_password"].as_str().unwrap();
    assert!(temporary.chars().count() >= 12);
    let guest_id = first["user"]["id"].as_str().unwrap().to_owned();

    // The same key and body replay the stored answer, credential included.
    let (status, replay) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(owner_token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replay, first);

    // The same key with another body is a digest conflict.
    let (status, error) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(owner_token),
        Some(key),
        Some(&json!({ "username": "Гость", "role": "admin" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");

    // A folded username collision keeps the receipt untouched.
    let (status, error) = create(&router, owner_token, "гость", "user").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_USERNAME_TAKEN");
    let users_count: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(users_count, 2);
    let preferences_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM preferences WHERE user_id = ? AND version = 1")
            .bind(&guest_id)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(preferences_count, 1);
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'create_user' AND target_id = ? AND outcome = 'success'",
    )
    .bind(&guest_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audited, 1);

    // The temporary password signs in once and stays bound to the rotation status.
    let (status, session) = login(&router, "Гость", temporary, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::OK);
    let guest_token = session["access_token"].as_str().unwrap();
    assert_eq!(
        call(&router, Method::GET, "/v1/me", Some(guest_token), None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/me/preferences",
            Some(guest_token),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    // After the issuance window the receipt only reports that it happened.
    sqlx::query("UPDATE admin_action_receipts SET created_at = created_at - 61000")
        .execute(&database)
        .await
        .unwrap();
    let (status, error) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(owner_token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_CREDENTIALS_ALREADY_ISSUED");
    assert!(error.get("temporary_password").is_none());
}

#[tokio::test]
async fn admin_updates_roles_and_status_with_version_checks() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let owner_id = owner["user"]["id"].as_str().unwrap().to_owned();
    let owner_version = owner["user"]["version"].as_i64().unwrap();

    let unknown = Uuid::new_v4();
    assert_eq!(
        call_key(
            &router,
            Method::PATCH,
            &format!("/v1/admin/users/{unknown}"),
            Some(owner_token),
            Some(Uuid::new_v4()),
            Some(&json!({ "status": "blocked", "version": 1 })),
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let (_, created) = create(&router, owner_token, "Гость", "user").await;
    let guest_id = created["user"]["id"].as_str().unwrap().to_owned();
    let temporary = created["temporary_password"].as_str().unwrap();
    let device_id = Uuid::new_v4();
    let (_, guest) = login(&router, "Гость", temporary, device_id).await;
    let guest_token = guest["access_token"].as_str().unwrap().to_owned();

    // Only the owner's own password change lifts the forced rotation.
    let (status, error) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "status": "active", "version": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    // Stale versions lose against the current row.
    let (status, error) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "status": "blocked", "version": 9 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "SYNC_CONFLICT");

    // Blocking revokes every live session of the account.
    let (status, updated) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "status": "blocked", "version": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["status"], "blocked");
    assert_eq!(updated["version"], 2);
    assert_eq!(
        call(&router, Method::GET, "/v1/me", Some(&guest_token), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&router, "Гость", temporary, device_id).await.0,
        StatusCode::UNAUTHORIZED
    );

    // The last active administrator cannot be demoted or blocked.
    let (status, error) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{owner_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "role": "user", "version": owner_version })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_LAST_ADMIN_PROTECTED");
    assert_eq!(
        call_key(
            &router,
            Method::PATCH,
            &format!("/v1/admin/users/{owner_id}"),
            Some(owner_token),
            Some(Uuid::new_v4()),
            Some(&json!({ "status": "blocked", "version": owner_version })),
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    // A second active administrator releases the protection. Restore the
    // account, promote it, and activate it through its own password change.
    let key = Uuid::new_v4();
    let (status, _) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(key),
        Some(&json!({ "status": "active", "version": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, replay) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(key),
        Some(&json!({ "status": "active", "version": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay["status"], "active");
    assert_eq!(replay["version"], 3);
    let (status, _) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "role": "admin", "version": 3 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let second_token = activate(&router, "Гость", temporary).await;
    let (status, _) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{owner_id}"),
        Some(&second_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "role": "user", "version": owner_version })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let audited: Vec<(String, String)> = sqlx::query_as(
        "SELECT action, target_id FROM audit_log WHERE action = 'update_user' ORDER BY created_at",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(
        audited,
        vec![
            ("update_user".to_owned(), guest_id.clone()),
            ("update_user".to_owned(), guest_id.clone()),
            ("update_user".to_owned(), guest_id.clone()),
            ("update_user".to_owned(), owner_id),
        ]
    );
}

#[tokio::test]
async fn admin_resets_passwords_and_revokes_every_session() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let (_, created) = create(&router, owner_token, "Гость", "user").await;
    let guest_id = created["user"]["id"].as_str().unwrap().to_owned();
    let first_temp = created["temporary_password"].as_str().unwrap().to_owned();
    let first_device = Uuid::new_v4();
    let first = login(&router, "Гость", &first_temp, first_device).await.1;
    let second = login(&router, "Гость", &first_temp, Uuid::new_v4()).await.1;

    let key = Uuid::new_v4();
    let path = format!("/v1/admin/users/{guest_id}/password-reset");
    let (status, reset) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reset["user"]["status"], "must_change_password");
    assert_eq!(reset["user"]["version"], 2);
    let second_temp = reset["temporary_password"].as_str().unwrap();
    assert_ne!(second_temp, first_temp);

    // Both devices lose their sessions and the old credential at once.
    for token in [
        first["access_token"].as_str(),
        second["access_token"].as_str(),
    ] {
        assert_eq!(
            call(&router, Method::GET, "/v1/me", token, None).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        call(
            &router,
            Method::POST,
            "/v1/auth/refresh",
            None,
            Some(&json!({
                "refresh_token": first["refresh_token"],
                "device_id": first_device,
                "request_id": Uuid::new_v4().to_string(),
            })),
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&router, "Гость", &first_temp, Uuid::new_v4()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&router, "Гость", second_temp, Uuid::new_v4()).await.0,
        StatusCode::OK
    );

    // The same key replays the same credential inside the issuance window.
    let (status, replay) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, reset);
    sqlx::query("UPDATE admin_action_receipts SET created_at = created_at - 61000")
        .execute(&database)
        .await
        .unwrap();
    let (status, error) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_CREDENTIALS_ALREADY_ISSUED");

    // A new explicit key issues a fresh credential for the same account.
    let (status, fresh) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(fresh["temporary_password"], reset["temporary_password"]);

    // A blocked account stays blocked after the reset.
    let _ = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "status": "blocked", "version": 3 })),
    )
    .await;
    let (status, after) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after["user"]["status"], "blocked");
    let stored: String = sqlx::query_scalar("SELECT status FROM users WHERE id = ?")
        .bind(&guest_id)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(stored, "blocked");
    assert_eq!(
        login_from(
            &router,
            "Гость",
            after["temporary_password"].as_str().unwrap(),
            Uuid::new_v4(),
            "127.0.0.2:1234",
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    let unknown = Uuid::new_v4();
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            &format!("/v1/admin/users/{unknown}/password-reset"),
            Some(owner_token),
            Some(Uuid::new_v4()),
            None,
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'reset_password' AND target_id = ?",
    )
    .bind(&guest_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audited, 3);
}

#[tokio::test]
async fn admin_lists_and_revokes_devices_of_any_account() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let (_, created) = create(&router, owner_token, "Гость", "user").await;
    let guest_id = created["user"]["id"].as_str().unwrap().to_owned();
    let temporary = created["temporary_password"].as_str().unwrap();
    let first_device = Uuid::new_v4();
    let second_device = Uuid::new_v4();
    let first = login(&router, "Гость", temporary, first_device).await.1;
    let second = login(&router, "Гость", temporary, second_device).await.1;

    let path = format!("/v1/admin/users/{guest_id}/devices");
    let (status, page) = call(&router, Method::GET, &path, Some(owner_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], false);
    let (first_id, second_id) = if first_device.to_string() < second_device.to_string() {
        (first_device.to_string(), second_device.to_string())
    } else {
        (second_device.to_string(), first_device.to_string())
    };
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], first_id);
    assert_eq!(items[1]["id"], second_id);
    assert!(items[0]["last_seen_at"].as_str().unwrap().ends_with('Z'));
    assert!(items[0].get("revoked_at").is_none());
    let mut device_keys: Vec<String> = page.as_object().unwrap().keys().cloned().collect();
    device_keys.sort();
    assert_eq!(device_keys, ["has_more", "items"]);

    // A revoked device appears with its timestamp.
    let revoke_path = format!("/v1/admin/users/{guest_id}/devices/{first_device}");
    let key = Uuid::new_v4();
    let (status, _) = call_key(
        &router,
        Method::DELETE,
        &revoke_path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/me",
            Some(first["access_token"].as_str().unwrap()),
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/me",
            Some(second["access_token"].as_str().unwrap()),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, replay) = call_key(
        &router,
        Method::DELETE,
        &revoke_path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(replay, Value::Null);
    // Revoking the same device under a new key stays a no-op success.
    assert_eq!(
        call_key(
            &router,
            Method::DELETE,
            &revoke_path,
            Some(owner_token),
            Some(Uuid::new_v4()),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (status, page) = call(&router, Method::GET, &path, Some(owner_token), None).await;
    assert_eq!(status, StatusCode::OK);
    let revoked = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|device| device["id"].as_str() == Some(&first_device.to_string()))
        .unwrap();
    let revoked_at = revoked["revoked_at"].as_str().unwrap();
    assert!(!revoked_at.is_empty());

    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'revoke_device' AND target_id = ?",
    )
    .bind(first_device.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audited, 1);

    // Unknown accounts and unknown devices keep separate 404 codes.
    assert_eq!(
        call(
            &router,
            Method::GET,
            &format!("/v1/admin/users/{}/devices", Uuid::new_v4()),
            Some(owner_token),
            None
        )
        .await
        .1["code"],
        "USER_NOT_FOUND"
    );
    let (status, error) = call_key(
        &router,
        Method::DELETE,
        &format!("/v1/admin/users/{guest_id}/devices/{}", Uuid::new_v4()),
        Some(owner_token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "DEVICE_NOT_FOUND");
}

#[tokio::test]
async fn admin_pages_are_sealed_per_administrator() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    for name in ["alpha", "beta", "gamma"] {
        assert_eq!(
            create(&router, owner_token, name, "user").await.0,
            StatusCode::CREATED
        );
    }

    let (status, page) = call(
        &router,
        Method::GET,
        "/v1/admin/users?limit=2",
        Some(owner_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], true);
    let first_page = page["items"].as_array().unwrap();
    assert_eq!(first_page[0]["username"], "alpha");
    assert_eq!(first_page[1]["username"], "beta");
    assert!(first_page[0].get("password_hash").is_none());
    assert!(first_page[0].get("created_at").is_none());
    let cursor = page["next_cursor"].as_str().unwrap().to_owned();

    let (status, page) = call(
        &router,
        Method::GET,
        &format!("/v1/admin/users?limit=2&cursor={cursor}"),
        Some(owner_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], false);
    let second_page = page["items"].as_array().unwrap();
    assert_eq!(second_page[0]["username"], "gamma");
    assert_eq!(second_page[1]["username"], "Владелец");
    assert!(page.get("next_cursor").is_none());

    // Garbage cursors and foreign cursors both fail validation.
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/admin/users?cursor=not-a-cursor",
            Some(owner_token),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, created) = create(&router, owner_token, "second", "admin").await;
    assert_eq!(status, StatusCode::CREATED);
    let second_token = activate(
        &router,
        "second",
        created["temporary_password"].as_str().unwrap(),
    )
    .await;
    let (status, error) = call(
        &router,
        Method::GET,
        &format!("/v1/admin/users?cursor={cursor}"),
        Some(&second_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    // Out-of-range limits are rejected before any query runs.
    for limit in ["0", "251"] {
        assert_eq!(
            call(
                &router,
                Method::GET,
                &format!("/v1/admin/users?limit={limit}"),
                Some(owner_token),
                None
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[path = "admin_accounts/deletion.rs"]
mod deletion;
