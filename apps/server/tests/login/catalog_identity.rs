use std::net::SocketAddr;

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use super::support::{login, set_like, setup, PASSWORD};

async fn batch(router: &Router, token: Option<&str>, payload: Value) -> (StatusCode, Value) {
    let mut req = Request::post("/v1/catalog/identity/resolve")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(req.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body =
        serde_json::from_slice(&to_bytes(response.into_body(), 128 * 1024).await.unwrap()).unwrap();
    (status, body)
}

#[tokio::test]
async fn catalog_identity_batch_preserves_likes_and_resolves_without_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let id = Uuid::new_v4();
    let missing = Uuid::new_v4();
    let external = "AAAAAAAAAAAAAAAAAAAAA1";
    let payload = json!({"refs":[
        {"kind":"canonical","recording_id":id},
        {"kind":"catalog","namespace":"spotify","external_id":external},
        {"kind":"canonical","recording_id":missing}
    ]});
    assert_eq!(
        batch(&router, None, payload.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        batch(
            &router,
            Some(token),
            json!({"refs": vec![payload["refs"][0].clone();17]})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        batch(
            &router,
            Some(token),
            json!({"refs":[{"kind":"catalog","namespace":"spotify","external_id":"../fixture"}]})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
          VALUES (?,'Song','song','unknown',0,3)",
    )
    .bind(id.to_string())
    .execute(&database)
    .await
    .unwrap();
    assert!(set_like(&router, token, id, Uuid::new_v4(), true, 0)
        .await
        .0
        .is_success());
    let (status, first) = batch(&router, Some(token), payload.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["items"][0]["recording"]["id"], id.to_string());
    assert_eq!(first["items"][0]["revision"], 3);
    assert_eq!(first["items"][1]["status"], "snapshot_unavailable");
    assert_eq!(first["items"][2]["status"], "missing");
    sqlx::query(
        "INSERT INTO catalog_external_ids (provider,entity_kind,external_id,recording_id,verified)
         VALUES ('spotify','recording',?,?,0)",
    )
    .bind(external)
    .bind(id.to_string())
    .execute(&database)
    .await
    .unwrap();
    let mut write = payload;
    write["intent"] = json!("like");
    assert_eq!(
        batch(&router, Some(token), write.clone()).await.1["items"][1]["status"],
        "ambiguous"
    );
    sqlx::query("UPDATE catalog_external_ids SET verified=1 WHERE external_id=?")
        .bind(external)
        .execute(&database)
        .await
        .unwrap();
    let (_, returned) = batch(&router, Some(token), write).await;
    assert_eq!(returned["items"][1]["recording"]["id"], id.to_string());
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM recordings),
        (SELECT count(*) FROM likes WHERE entity_id=? AND active=1), (SELECT count(*) FROM likes)",
    )
    .bind(id.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(counts, (1, 1, 1));
}
