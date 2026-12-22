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

async fn search(router: &Router, token: Option<&str>, query: &str) -> (StatusCode, Value) {
    let mut req = Request::get(format!(
        "/v1/catalog/search?q={query}&kind=recording&exact=true"
    ))
    .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body =
        serde_json::from_slice(&to_bytes(response.into_body(), 128 * 1024).await.unwrap()).unwrap();
    (status, body)
}

#[tokio::test]
async fn exact_canonical_search_preserves_likes_and_never_creates_entries() {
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
    let external = "AAAAAAAAAAAAAAAAAAAAA1";
    assert_eq!(
        search(&router, None, external).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        search(&router, Some(token), external).await.1["items"],
        json!([])
    );
    sqlx::query(
        "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision)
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
    assert_eq!(
        search(&router, Some(token), &id.to_string()).await.1["items"][0]["recording"]["id"],
        id.to_string()
    );
    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id,verified)
         VALUES ('spotify','recording',?,?,0)",
    )
    .bind(external)
    .bind(id.to_string())
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        search(&router, Some(token), external).await.1["items"],
        json!([])
    );
    sqlx::query("UPDATE catalog_external_ids SET verified=1 WHERE external_id=?")
        .bind(external)
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        search(&router, Some(token), external).await.1["items"][0]["recording"]["id"],
        id.to_string()
    );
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
