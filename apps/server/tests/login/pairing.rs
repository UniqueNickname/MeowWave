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

const ROOT: &str = "/v1/me/device-pairings";
const CLAIM: &str = "/v1/auth/device-pairings/claim";
const REDEEM: &str = "/v1/auth/device-pairings/redeem";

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
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn trusted_login(db: &sqlx::SqlitePool, router: &Router, name: &str) -> (StatusCode, Value) {
    let enrollment = meowwave_server::auth::issue_desktop_enrollment(db, name)
        .await
        .unwrap();
    let proof = "A".repeat(43);
    post(router, "/v1/auth/login", None, json!({"username":name,"password":PASSWORD,"device":{"id":Uuid::new_v4(),"name":"Desktop","platform":"windows"},"desktop_proof":proof,"desktop_enrollment":&*enrollment})).await
}

fn claim(challenge: &Value, install: Uuid, secret: &str) -> Value {
    json!({"challenge":challenge,"installation_id":install,"claim_secret":secret,"device_name":"Galaxy A51"})
}
fn redeem(claim: &Value, request_id: Uuid) -> Value {
    json!({"challenge":claim["challenge"],"installation_id":claim["installation_id"],"claim_secret":claim["claim_secret"],"request_id":request_id})
}
fn owner_path(pairing: &Value) -> String {
    format!("{ROOT}/{}", pairing["id"].as_str().unwrap())
}

#[tokio::test]
async fn qr_requires_owner_approval_and_replays_only_same_claimant_and_request() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let (code, desktop) = trusted_login(&db, &router, "Владелец").await;
    assert_eq!(code, StatusCode::OK);
    let access = desktop["access_token"].as_str().unwrap();
    let (code, pair) = post(&router, ROOT, Some(access), Value::Null).await;
    assert_eq!(code, StatusCode::CREATED);
    assert!(pair["challenge"].as_str().unwrap().len() == 43);
    let path = owner_path(&pair);
    let claimant = claim(&pair["challenge"], Uuid::new_v4(), &"A".repeat(43));
    let other = claim(&pair["challenge"], Uuid::new_v4(), &"B".repeat(43));
    let request_id = Uuid::new_v4();
    let redemption = redeem(&claimant, request_id);
    let (code, pending) = post(&router, CLAIM, None, claimant.clone()).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(pending["state"], "claimed");
    assert_eq!(
        post(&router, CLAIM, None, claimant.clone()).await.1,
        pending
    );
    assert_eq!(
        post(&router, CLAIM, None, other.clone()).await.1["code"],
        "PAIRING_UNAVAILABLE"
    );
    assert_eq!(
        post(&router, REDEEM, None, redemption.clone()).await.1["code"],
        "PAIRING_PENDING"
    );
    let (_, owner) = protected(&router, Method::GET, &path, Some(access)).await;
    assert_eq!(owner["code"], pending["code"]);
    assert_eq!(owner["device_name"], "Galaxy A51");
    let wrong = if owner["code"] == "000000" {
        "111111"
    } else {
        "000000"
    };
    assert_eq!(
        post(
            &router,
            &format!("{path}/approve"),
            Some(access),
            json!({"code":wrong})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(
            &router,
            &format!("{path}/approve"),
            Some(access),
            json!({"code":owner["code"]})
        )
        .await
        .1["state"],
        "approved"
    );
    assert_eq!(
        post(&router, REDEEM, None, redeem(&other, request_id))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (code, phone) = post(&router, REDEEM, None, redemption.clone()).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(phone["user"]["id"], desktop["user"]["id"]);
    assert_ne!(phone["device_id"], desktop["device_id"]);
    assert_ne!(phone["access_token"], desktop["access_token"]);
    assert_eq!(
        post(&router, REDEEM, None, redemption.clone()).await.1,
        phone
    );
    assert_eq!(
        post(&router, REDEEM, None, redeem(&claimant, Uuid::new_v4()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let platform: String = sqlx::query_scalar("SELECT platform FROM devices WHERE id=?")
        .bind(phone["device_id"].as_str().unwrap())
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(platform, "android");
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(access))
            .await
            .0,
        StatusCode::OK
    );
    let phone_access = phone["access_token"].as_str().unwrap();
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me/preferences",
            Some(phone_access)
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        post(&router, ROOT, Some(phone_access), Value::Null).await.0,
        StatusCode::FORBIDDEN
    );
    let (refresh_status, rotated) = refresh(
        &router,
        phone["refresh_token"].as_str().unwrap(),
        Uuid::parse_str(phone["device_id"].as_str().unwrap()).unwrap(),
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(refresh_status, StatusCode::OK);
    assert_eq!(rotated["desktop_authorized"], false);
    assert_eq!(
        post(&router, REDEEM, None, redemption.clone()).await.0,
        StatusCode::CONFLICT
    );
    let phone_access = rotated["access_token"].as_str().unwrap();
    let revoke = format!("/v1/me/devices/{}", phone["device_id"].as_str().unwrap());
    assert_eq!(
        protected(&router, Method::DELETE, &revoke, Some(access))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        post(&router, REDEEM, None, redemption).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(phone_access))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(access))
            .await
            .0,
        StatusCode::OK
    );
    let events: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE action='pair_android'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(events, 1);
}

#[tokio::test]
async fn only_one_concurrent_claim_and_cancel_or_expiry_prevents_redemption() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let (_, desktop) = trusted_login(&db, &router, "Владелец").await;
    let access = desktop["access_token"].as_str().unwrap();
    let (_, pair) = post(&router, ROOT, Some(access), Value::Null).await;
    let a = claim(&pair["challenge"], Uuid::new_v4(), &"A".repeat(43));
    let b = claim(&pair["challenge"], Uuid::new_v4(), &"B".repeat(43));
    let (a_res, b_res) = tokio::join!(
        post(&router, CLAIM, None, a.clone()),
        post(&router, CLAIM, None, b.clone())
    );
    assert_ne!(a_res.0, b_res.0);
    let winner = if a_res.0 == StatusCode::OK { a } else { b };
    let path = owner_path(&pair);
    assert_eq!(
        protected(&router, Method::DELETE, &path, Some(access))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        post(&router, REDEEM, None, redeem(&winner, Uuid::new_v4()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (_, pair) = post(&router, ROOT, Some(access), Value::Null).await;
    let claimant = claim(&pair["challenge"], Uuid::new_v4(), &"C".repeat(43));
    sqlx::query("UPDATE account_pairings SET expires_at=0 WHERE id=?")
        .bind(pair["id"].as_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        post(&router, CLAIM, None, claimant).await.0,
        StatusCode::CONFLICT
    );
    let (_, pair) = post(&router, ROOT, Some(access), Value::Null).await;
    let claimant = claim(&pair["challenge"], Uuid::new_v4(), &"D".repeat(43));
    let (_, status) = post(&router, CLAIM, None, claimant.clone()).await;
    assert_eq!(
        post(
            &router,
            &format!("{}/approve", owner_path(&pair)),
            Some(access),
            json!({"code":status["code"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    sqlx::query("UPDATE users SET version=version+1 WHERE id=?")
        .bind(desktop["user"]["id"].as_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        post(&router, REDEEM, None, redeem(&claimant, Uuid::new_v4()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices WHERE platform='android'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn unrelated_account_cannot_approve_and_issuer_logout_invalidates_request() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    sqlx::query("INSERT INTO users (id,username,username_key,password_hash,role,status,version,created_at,updated_at) SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&db).await.unwrap();
    let (_, bob) = trusted_login(&db, &router, "Bob").await;
    let (_, owner) = trusted_login(&db, &router, "Владелец").await;
    let bob_access = bob["access_token"].as_str().unwrap();
    let owner_access = owner["access_token"].as_str().unwrap();
    let (code, pair) = post(&router, ROOT, Some(bob_access), Value::Null).await;
    assert_eq!(code, StatusCode::CREATED);
    let claimant = claim(&pair["challenge"], Uuid::new_v4(), &"A".repeat(43));
    let (_, status) = post(&router, CLAIM, None, claimant.clone()).await;
    let path = owner_path(&pair);
    assert_eq!(
        protected(&router, Method::GET, &path, Some(owner_access))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(
            &router,
            &format!("{path}/approve"),
            Some(owner_access),
            json!({"code":status["code"]})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(
            &router,
            &format!("{path}/approve"),
            Some(bob_access),
            json!({"code":status["code"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        protected(&router, Method::POST, "/v1/auth/logout", Some(bob_access))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        post(&router, REDEEM, None, redeem(&claimant, Uuid::new_v4()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        protected(&router, Method::GET, "/v1/me", Some(owner_access))
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn manual_android_login_after_pairing_reuses_the_same_account_bound_device() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let (_, desktop) = trusted_login(&db, &router, "Владелец").await;
    let access = desktop["access_token"].as_str().unwrap();
    let (_, pair) = post(&router, ROOT, Some(access), Value::Null).await;
    let (_, info) = protected(&router, Method::GET, "/v1/server/info", None).await;
    assert_eq!(pair["server_id"], info["server_id"]);
    let installation = Uuid::new_v4();
    let claimant = claim(&pair["challenge"], installation, &"A".repeat(43));
    let (_, status) = post(&router, CLAIM, None, claimant.clone()).await;
    assert_eq!(
        post(
            &router,
            &format!("{}/approve", owner_path(&pair)),
            Some(access),
            json!({"code":status["code"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, phone) = post(&router, REDEEM, None, redeem(&claimant, Uuid::new_v4())).await;
    let input = json!({"username":"Владелец","password":PASSWORD,"device":{"id":Uuid::new_v4(),"name":"Galaxy A51","platform":"android","installation_id":installation}});
    let (status, manual) = post(&router, "/v1/auth/login", None, input.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(manual["device_id"], phone["device_id"]);
    assert_eq!(manual["desktop_authorized"], false);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/me",
            phone["access_token"].as_str()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices WHERE platform='android'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 1);
    let path = format!("/v1/me/devices/{}", phone["device_id"].as_str().unwrap());
    assert_eq!(
        protected(&router, Method::DELETE, &path, Some(access))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        post(&router, "/v1/auth/login", None, input).await.0,
        StatusCode::FORBIDDEN
    );
}
