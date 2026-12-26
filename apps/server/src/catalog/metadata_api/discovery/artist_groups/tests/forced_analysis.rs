use super::*;

#[tokio::test]
async fn forced_artist_analysis_merges_profiles_and_albums_without_import_preview() {
    let folder = tempfile::tempdir().unwrap();
    let database = crate::open_database(&folder.path().join("force.sqlite"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let proofs = Arc::new(AtomicUsize::new(0));
    let api = fixture_server(proofs.clone());
    let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
    let (_, mut catalog) =
        crate::catalog::router(database.clone(), XChaCha20Poly1305::new(&[0; 32].into()));
    let state = Arc::get_mut(&mut catalog).unwrap();
    state.discovery = Some(crate::metadata::deezer::Deezer::for_local_test(address));
    state.monochrome = Some(crate::metadata::monochrome::Monochrome::for_local_test(
        database.clone(),
        address,
    ));
    state.netease = None;
    state.bandcamp = None;
    state.khinsider = None;
    state.metadata = None;
    let root = {
        let mut tx = database.begin().await.unwrap();
        let identity = crate::catalog::artist_identity::import(
            &mut tx,
            DiscoveryArtist {
                id: "10".into(),
                name: "Aikko".into(),
                artwork: None,
                release_count: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        identity.id
    };
    // This is a real admin endpoint; a missing session must not issue catalog requests.
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    let route = Router::new()
        .route(
            "/force",
            axum::routing::post(crate::catalog::metadata_api::artist_deduplication::analyze),
        )
        .with_state(catalog.clone());
    let unauthorized = route
        .oneshot(
            Request::post("/force")
                .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"artist_id":root}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(proofs.load(Ordering::SeqCst), 0);
    let result = crate::catalog::metadata_api::discovery::import_artist::force(&catalog, &root)
        .await
        .unwrap();
    assert_eq!(result["artist_id"], root);
    assert_eq!(result["artist_profiles"], 2);
    assert_eq!(result["release_aliases"], 2);
    let mut db = database.acquire().await.unwrap();
    let resolved = groups::resolve_keys(&mut db, &["10", "mc-b-20", "mc-b-21"])
        .await
        .unwrap();
    assert_eq!(resolved.get("10"), Some(&root));
    assert_eq!(resolved.get("mc-b-20"), Some(&root));
    assert!(!resolved.contains_key("mc-b-21"));
    drop(db);
    let previews: i64 = sqlx::query_scalar("SELECT count(*) FROM import_previews")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(previews, 0);
    // Corrupt only the *fresh* display snapshot, not any durable identity.
    // A second explicit run must regenerate it immediately instead of taking
    // the daily import cache or warm artist page snapshot shortcut.
    let saved: Option<String> =
        sqlx::query_scalar("SELECT payload FROM artist_discography_snapshots WHERE artist_id=?")
            .bind(&root)
            .fetch_optional(&database)
            .await
            .unwrap();
    let mut saved: Value =
        serde_json::from_str(&saved.expect("manual page should publish a snapshot")).unwrap();
    saved["albums"][0]["title"] = json!("stale fixture title");
    sqlx::query("UPDATE artist_discography_snapshots SET payload=? WHERE artist_id=?")
        .bind(saved.to_string())
        .bind(&root)
        .execute(&database)
        .await
        .unwrap();
    let repeated = crate::catalog::metadata_api::discovery::import_artist::force(&catalog, &root)
        .await
        .unwrap();
    assert_eq!(repeated["artist_profiles"], 2);
    let current: String =
        sqlx::query_scalar("SELECT payload FROM artist_discography_snapshots WHERE artist_id=?")
            .bind(&root)
            .fetch_one(&database)
            .await
            .unwrap();
    assert!(!current.contains("stale fixture title"));
    server.abort();
}
