use super::support::{protected, refresh, setup, PASSWORD};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;
use uuid::Uuid;

async fn post(
    router: &Router,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let res = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 8192).await.unwrap();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

fn attempt(device: Uuid, platform: &str, proof: Option<&str>, enrollment: Option<&str>) -> Value {
    let mut body = json!({"username":"Владелец","password":PASSWORD,"device":{"id":device,"name":"Device","platform":platform}});
    if let Some(proof) = proof {
        body["desktop_proof"] = json!(proof);
    }
    if let Some(enrollment) = enrollment {
        body["desktop_enrollment"] = json!(enrollment);
    }
    body
}

#[tokio::test]
async fn password_and_spoofed_windows_platform_do_not_grant_desktop_capability() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let id = Uuid::new_v4();
    let proof = "A".repeat(43);
    let (code, personal) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(id, "windows", Some(&proof), None),
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(personal["desktop_authorized"], false);
    let personal_access = personal["access_token"].as_str().unwrap();
    assert_eq!(
        post(
            &router,
            "/v1/me/device-pairings",
            Some(personal_access),
            Value::Null
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(
            &router,
            "/v1/me/desktop-enrollment",
            Some(personal_access),
            json!({"proof":proof})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let code = meowwave_server::auth::issue_desktop_enrollment(&db, "Владелец")
        .await
        .unwrap();
    let (status, desktop) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(id, "windows", Some(&proof), Some(&code)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(desktop["desktop_authorized"], true);
    let token = desktop["access_token"].as_str().unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(personal_access))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post(
            &router,
            "/v1/auth/login",
            None,
            attempt(id, "windows", None, None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(
            &router,
            "/v1/auth/login",
            None,
            attempt(Uuid::new_v4(), "windows", Some(&proof), Some(&code))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me/desktop-enrollment",
            Some(token)
        )
        .await
        .1["desktop_authorized"],
        true
    );
    let (_, rotated) = refresh(
        &router,
        desktop["refresh_token"].as_str().unwrap(),
        id,
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(rotated["desktop_authorized"], true);
    let (_, android) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(Uuid::new_v4(), "android", None, None),
    )
    .await;
    assert_eq!(android["desktop_authorized"], false);
    assert_eq!(android["user"]["role"], "admin");
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me/preferences",
            android["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn operator_enrollment_is_account_bound_and_android_cannot_consume_it() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let code = meowwave_server::auth::issue_desktop_enrollment(&db, "Владелец")
        .await
        .unwrap();
    let proof = "A".repeat(43);
    let id = Uuid::new_v4();
    assert_eq!(
        post(
            &router,
            "/v1/auth/login",
            None,
            attempt(id, "android", Some(&proof), Some(&code))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let mut wrong = attempt(id, "windows", Some(&proof), Some(&code));
    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at) SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&db).await.unwrap();
    wrong["username"] = json!("Bob");
    assert_eq!(
        post(&router, "/v1/auth/login", None, wrong).await.0,
        StatusCode::FORBIDDEN
    );
    let (_, desktop) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(id, "windows", Some(&proof), Some(&code)),
    )
    .await;
    assert_eq!(desktop["desktop_authorized"], true);
    let (status, relogin) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(id, "windows", Some(&proof), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(relogin["desktop_authorized"], true);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            desktop["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn migrated_legacy_session_enrolls_first_proof_without_reissuing_credentials() {
    use meowwave_server::{
        auth::{auth_router, bootstrap_admin},
        open_database, sqlite_options,
    };
    use sha2::{Digest, Sha256};
    use sqlx::sqlite::SqlitePoolOptions;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.sqlite");
    let previous = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlite_options(&path))
        .await
        .unwrap();
    {
        let mut connection = previous.acquire().await.unwrap();
        sqlx::migrate!()
            .run_to(154, &mut *connection)
            .await
            .unwrap();
    }
    bootstrap_admin(&previous, "Владелец", PASSWORD)
        .await
        .unwrap();
    let owner: String = sqlx::query_scalar("SELECT id FROM users WHERE username_key='владелец'")
        .fetch_one(&previous)
        .await
        .unwrap();
    let id = Uuid::new_v4();
    let token = "X".repeat(43);
    sqlx::query(
        "INSERT INTO devices(id,user_id,name,platform,last_seen) VALUES (?,?, 'PC','windows',0)",
    )
    .bind(id.to_string())
    .bind(&owner)
    .execute(&previous)
    .await
    .unwrap();
    sqlx::query("INSERT INTO sessions(id,user_id,device_id,access_hash,refresh_hash,expires_at,access_expires_at) VALUES (?,?,?,?,?,unixepoch('now')*1000+600000,unixepoch('now')*1000+600000)")
        .bind(Uuid::new_v4().to_string()).bind(&owner).bind(id.to_string()).bind(Sha256::digest(token.as_bytes()).to_vec()).bind(vec![1u8;32]).execute(&previous).await.unwrap();
    previous.close().await;
    let db = open_database(&path).await.unwrap();
    let router = auth_router(db.clone(), &dir.path().join("key"))
        .await
        .unwrap();
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me/desktop-enrollment",
            Some(&token)
        )
        .await
        .1["desktop_authorized"],
        true
    );
    let proof = "A".repeat(43);
    assert_eq!(
        post(
            &router,
            "/v1/auth/login",
            None,
            attempt(id, "windows", None, None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for _ in 0..2 {
        assert_eq!(
            post(
                &router,
                "/v1/me/desktop-enrollment",
                Some(&token),
                json!({"proof":proof})
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        post(
            &router,
            "/v1/me/desktop-enrollment",
            Some(&token),
            json!({"proof":"B".repeat(43)})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (_, desktop) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(id, "windows", Some(&proof), None),
    )
    .await;
    assert_eq!(desktop["desktop_authorized"], true);
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(&token))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT proof_hash FROM desktop_device_keys WHERE device_id=?")
            .bind(id.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(stored, Sha256::digest(proof.as_bytes()).to_vec());
}

#[tokio::test]
async fn desktop_admin_endpoints_require_both_capability_and_role_even_after_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let id = Uuid::new_v4();
    let (_, personal) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(id, "windows", None, None),
    )
    .await;
    let phone_id = Uuid::new_v4();
    let (_, android) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(phone_id, "android", None, None),
    )
    .await;
    let (_, rotated) = refresh(
        &router,
        android["refresh_token"].as_str().unwrap(),
        phone_id,
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(rotated["desktop_authorized"], false);
    let proof = "A".repeat(43);
    let code = meowwave_server::auth::issue_desktop_enrollment(&db, "Владелец")
        .await
        .unwrap();
    let (_, desktop) = post(
        &router,
        "/v1/auth/login",
        None,
        attempt(Uuid::new_v4(), "windows", Some(&proof), Some(&code)),
    )
    .await;
    assert_eq!(desktop["desktop_authorized"], true);
    // Existing admin paths must reject both an actual Android session and a
    // password-authenticated session claiming Windows without enrollment.
    for session in [&personal, &rotated] {
        let token = session["access_token"].as_str().unwrap();
        for path in [
            "/v1/admin/users",
            "/v1/admin/ai-settings",
            "/v1/admin/backups",
            "/v1/admin/jobs",
        ] {
            assert_eq!(
                protected(&router, Method::GET, path, Some(token)).await.0,
                StatusCode::FORBIDDEN,
                "{path}"
            );
        }
        assert_eq!(
            protected(&router, Method::GET, "/v1/me/preferences", Some(token))
                .await
                .0,
            StatusCode::OK
        );
    }
    let token = desktop["access_token"].as_str().unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/admin/users", Some(token))
            .await
            .0,
        StatusCode::OK
    );
    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at) SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&db).await.unwrap();
    let code = meowwave_server::auth::issue_desktop_enrollment(&db, "Bob")
        .await
        .unwrap();
    let mut member = attempt(Uuid::new_v4(), "windows", Some(&proof), Some(&code));
    member["username"] = json!("Bob");
    let (_, member) = post(&router, "/v1/auth/login", None, member).await;
    assert_eq!(member["desktop_authorized"], true);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/admin/users",
            member["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
}
