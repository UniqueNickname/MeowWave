use super::*;

async fn get_artist(app: &Router, id: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::get(format!("/v1/catalog/discovery?scope=artist&id={id}"))
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn discography_snapshot_is_canonical_authenticated_and_policy_scoped() {
    let folder = tempfile::tempdir().unwrap();
    let database = crate::open_database(&folder.path().join("artist.sqlite"))
        .await
        .unwrap();
    let password = "test passphrase for local administrators only";
    crate::auth::bootstrap_admin(&database, "Owner", password)
        .await
        .unwrap();
    let owner: String = sqlx::query_scalar("SELECT id FROM users WHERE role='admin'")
        .fetch_one(&database)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO users SELECT ?, 'Listener', 'listener',password_hash,'user',
                 'active',1,created_at,updated_at FROM users WHERE id=?",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&owner)
    .execute(&database)
    .await
    .unwrap();

    let id = {
        let mut tx = database.begin().await.unwrap();
        let artist = crate::catalog::artist_identity::import(
            &mut tx,
            crate::metadata::deezer::DiscoveryArtist {
                id: "123".into(),
                name: "Fixture artist".into(),
                artwork: None,
                release_count: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        artist.id
    };
    sqlx::query(
        "INSERT INTO hidden_artist_releases (user_id, artist_id, release_id, title)
         VALUES (?,?,?,?)",
    )
    .bind(&owner)
    .bind(&id)
    .bind("456")
    .bind("Private hide decision")
    .execute(&database)
    .await
    .unwrap();

    let auth = crate::auth::auth_router(database.clone(), &folder.path().join("key.pem"))
        .await
        .unwrap();
    let login = |name: &'static str| {
        let auth = auth.clone();
        async move {
            let response = auth.oneshot(
                Request::post("/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
                    .body(Body::from(json!({"username":name,"password":password,
                        "device":{"id":Uuid::new_v4(),"name":"Discography fixture","platform":"windows"}
                    }).to_string())).unwrap(),
            ).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
            serde_json::from_slice::<Value>(&body).unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let token = login("Owner").await;
    let listener_token = login("Listener").await;

    let calls = Arc::new(AtomicUsize::new(0));
    let upstream = Router::new()
        .route("/artist/123", get(|| async { Json(json!({"id":123,"name":"Fixture artist"})) }))
        .route("/artist/123/albums", get({
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                async {
                    Json(json!({"data":[{"id":456,"title":"Fixture release","record_type":"album",
                        "cover_big":"https://cdn-images.dzcdn.net/images/cover/0123456789abcdef/500x500-000000-80-0-0.jpg"}]}))
                }
            }
        }))
        .route("/artist/123/top", get(|| async { Json(json!({"data":[]})) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = crate::metadata::deezer::Deezer::for_local_test(listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let catalog = Arc::new(Catalog {
        artist_evidence_flight: Default::default(),
        database: database.clone(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        metadata: None,
        discovery: Some(provider),
        bandcamp: None,
        netease: None,
        monochrome: None,
        khinsider: None,
        artwork: None,
    });
    let app = recording_routes().with_state(catalog.clone());
    let (status, cold) = get_artist(&app, "123", Some(&token)).await;
    assert_eq!(status, StatusCode::OK, "{cold}");
    assert_eq!(cold["artists"][0]["id"], id);
    assert_eq!(cold["albums"][0]["title"], "Fixture release");
    assert!(cold["albums"][0]["artwork"].is_string());
    let artist = Uuid::parse_str(&id).unwrap();
    let cover = discovery::artist_page_cache::album_cover(&catalog, artist, "456")
        .await
        .unwrap();
    assert_eq!(cover.as_deref(), cold["albums"][0]["artwork"].as_str());
    for (auth, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(&listener_token), StatusCode::NO_CONTENT),
    ] {
        let mut req = Request::get(format!("/v1/catalog/artists/{artist}/albums/999/artwork"))
            .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
        if let Some(token) = auth {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let reply = app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(reply.status(), expected);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let stored: (String, String) = sqlx::query_as(
        "SELECT context, payload FROM artist_discography_snapshots WHERE artist_id=?",
    )
    .bind(&id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert!(!stored.1.contains("Private hide decision"));
    server.abort();

    let (status, warm) = get_artist(&app, &id, Some(&listener_token)).await;
    assert_eq!(status, StatusCode::OK, "{warm}");
    assert_eq!(warm["albums"], cold["albums"]);
    assert_eq!(
        get_artist(&app, &id, None).await.0,
        StatusCode::UNAUTHORIZED
    );

    sqlx::query("UPDATE central_source_policy SET version=version+1, overrides=? WHERE id=1")
        .bind(
            r#"[{"source":"deezer","operation":"metadata","enabled":false,"priority":1},
                 {"source":"deezer","operation":"artwork","enabled":false,"priority":1}]"#,
        )
        .execute(&database)
        .await
        .unwrap();
    let (status, disabled) = get_artist(&app, &id, Some(&listener_token)).await;
    assert_eq!(status, StatusCode::OK, "{disabled}");
    assert_eq!(disabled["albums"][0]["title"], "Fixture release");
    assert!(disabled["albums"][0]["artwork"].is_null());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let context: String =
        sqlx::query_scalar("SELECT context FROM artist_discography_snapshots WHERE artist_id=?")
            .bind(&id)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_ne!(context, stored.0);
}
