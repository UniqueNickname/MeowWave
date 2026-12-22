use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::Value;
use tower::ServiceExt;

const PASSWORD: &str = "local synthetic test passphrase";

async fn post(
    app: &Router,
    path: &str,
    token: Option<&str>,
    data: Value,
    key: Option<Uuid>,
) -> (StatusCode, Value) {
    let mut request = Request::post(path)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        request = request.header("Idempotency-Key", key.to_string());
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(data.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn login(app: &Router, name: &str) -> String {
    let (status, reply) = post(
        app,
        "/v1/auth/login",
        None,
        json!({
            "username":name, "password":PASSWORD,
            "device":{"id":Uuid::new_v4(),"name":"Exact link test","platform":"windows"},
        }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    reply["access_token"].as_str().unwrap().into()
}

#[tokio::test]
async fn exact_link_requires_explicit_local_admin_and_keeps_existing_artist_and_profiles() {
    let folder = tempfile::tempdir().unwrap();
    let db = crate::open_database(&folder.path().join("exact-links.sqlite"))
        .await
        .unwrap();
    crate::auth::bootstrap_admin(&db, "Owner", PASSWORD)
        .await
        .unwrap();
    let listener_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO users SELECT ?, 'Listener', 'listener',password_hash,'user',
        'active',1,created_at,updated_at FROM users WHERE role='admin'",
    )
    .bind(&listener_id)
    .execute(&db)
    .await
    .unwrap();
    let root = {
        let mut tx = db.begin().await.unwrap();
        let saved = artist_identity::import(
            &mut tx,
            DiscoveryArtist {
                id: "80".into(),
                name: "Fixture".into(),
                artwork: None,
                release_count: None,
            },
        )
        .await
        .unwrap()
        .id;
        sqlx::query("INSERT INTO followed_artists VALUES(?,?,1,1,1)")
            .bind(&listener_id)
            .bind(&saved)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        saved
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let upstream = Router::new()
        .route(
            "/api/search/get",
            get(|| async { Json(json!({"code":200,"result":{"albums":[]}})) }),
        )
        .route(
            "/api/artist/91",
            get(|| async {
                Json(json!({"code":200,"artist":{"id":91,"name":"Fixture"},"hotSongs":[]}))
            }),
        )
        .route(
            "/api/artist/92",
            get(|| async {
                Json(json!({"code":200,"artist":{"id":92,"name":"Fixture"},"hotSongs":[]}))
            }),
        );
    let backend = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let catalog = Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        discovery: None,
        monochrome: None,
        netease: Some(Arc::new(crate::metadata::netease::Netease::for_local_test(
            db.clone(),
            address,
        ))),
        bandcamp: None,
        khinsider: None,
        database: db.clone(),
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        metadata: None,
        artwork: None,
        local_identity: Default::default(),
    };
    let auth = crate::auth::auth_router(db.clone(), &folder.path().join("key"))
        .await
        .unwrap();
    let admin = login(&auth, "Owner").await;
    let user = login(&auth, "Listener").await;
    let app = auth_router();
    fn auth_router() -> Router<Arc<Catalog>> {
        Router::new()
            .route(
                "/v1/admin/exact-artist-links/{id}/preview",
                axum::routing::post(preview),
            )
            .route(
                "/v1/admin/exact-artist-links/{id}",
                axum::routing::post(confirm),
            )
    }
    let app = app.with_state(Arc::new(catalog));
    let path = format!("/v1/admin/exact-artist-links/{root}");
    let review = format!("{path}/preview");
    let body = json!({"candidate_id":"ne-b-91"});
    let confirmation = json!({"candidate_id":"ne-b-91","expected_discovery_ids":["80"]});
    for (route, data) in [(&review, body.clone()), (&path, confirmation.clone())] {
        assert_eq!(
            post(&app, route, Some(&user), data, Some(Uuid::new_v4()))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        post(
            &app,
            &review,
            Some(&admin),
            json!({"candidate_id":"https://example.com/91"}),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, previewed) = post(&app, &review, Some(&admin), body, None).await;
    assert_eq!(status, StatusCode::OK, "{previewed}");
    assert_eq!(previewed["candidate_id"], "ne-b-91");
    assert_eq!(previewed["discovery_ids"], json!(["80"]));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM artist_identity_members")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        post(
            &app,
            &path,
            Some(&admin),
            json!({"candidate_id":"ne-b-91","expected_discovery_ids":["88"]}),
            Some(Uuid::new_v4())
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let key = Uuid::new_v4();
    for _ in 0..2 {
        assert_eq!(
            post(&app, &path, Some(&admin), confirmation.clone(), Some(key))
                .await
                .0,
            StatusCode::OK
        );
    }
    assert_eq!(
        post(
            &app,
            &review,
            Some(&admin),
            json!({"candidate_id":"ne-b-92"}),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(sqlx::query_scalar::<_, String>("SELECT artist_id FROM canonical_discovery_artist_identities WHERE discovery_id='ne-b-91'").fetch_one(&db).await.unwrap(), root);
    assert!(sqlx::query_scalar::<_, String>(
        "SELECT artist_id FROM discovery_artist_identities WHERE discovery_id='ne-b-92'"
    )
    .fetch_optional(&db)
    .await
    .unwrap()
    .is_none());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM audit_log WHERE action=?")
            .bind(ACTION)
            .fetch_one(&db)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT entity_id FROM canonical_followed_artists WHERE user_id=?"
        )
        .bind(&listener_id)
        .fetch_one(&db)
        .await
        .unwrap(),
        root
    );
    backend.abort();
}
