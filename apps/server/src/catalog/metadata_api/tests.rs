use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use tower::ServiceExt;

#[tokio::test]
async fn authenticated_catalog_reads_do_not_consume_import_quota() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("metadata.sqlite"))
        .await
        .unwrap();
    let password = "password-for-metadata-quota-test";
    crate::auth::bootstrap_admin(&database, "Owner", password)
        .await
        .unwrap();
    let auth = crate::auth::auth_router(database.clone(), &directory.path().join("key.pem"))
        .await
        .unwrap();
    let peer = ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap());
    let login = auth
        .oneshot(
            Request::post("/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(peer)
                .body(Body::from(
                    json!({
                        "username": "Owner", "password": password,
                        "device": {"id": Uuid::new_v4(), "name": "Test", "platform": "windows"}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let body = to_bytes(login.into_body(), 64 * 1024).await.unwrap();
    let login: Value = serde_json::from_slice(&body).unwrap();
    let token = login["access_token"].as_str().unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );

    let calls = Arc::new(AtomicUsize::new(0));
    let source = Router::new()
        .route("/album/123", get(|| async {
            Json(json!({"id":123,"title":"Album","artist":{"id":1,"name":"Artist"}}))
        }))
        .route("/album/123/tracks", get({
            let calls = Arc::clone(&calls);
            move || {
                let calls = Arc::clone(&calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"data":[{"id":456,"title":"Song","duration":180,"artist":{"id":1,"name":"Artist"}}]}))
                }
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = crate::metadata::deezer::Deezer::for_local_test(listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, source).await.unwrap() });
    let catalog = Arc::new(Catalog {
        database,
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        metadata: None,
        discovery: Some(discovery),
        artwork: None,
        local_identity: Default::default(),
    });
    let peer = "127.0.0.1:1234".parse().unwrap();
    for _ in 0..10 {
        charge_import(&catalog, peer, &headers).await.unwrap();
    }
    assert!(matches!(
        charge_import(&catalog, peer, &headers).await,
        Err(AuthFailure::RateLimited(_))
    ));
    let api = Router::new()
        .route("/discovery", get(discover))
        .with_state(catalog);
    for _ in 0..65 {
        let response = api
            .clone()
            .oneshot(
                Request::get("/discovery?scope=release&id=123")
                    .extension(ConnectInfo(peer))
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let response = api
        .oneshot(
            Request::get("/discovery?scope=release&id=123")
                .extension(ConnectInfo(peer))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    task.abort();
}
