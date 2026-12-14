use super::*;

#[tokio::test]
async fn song_radio_recovers_artist_when_youtube_music_is_unavailable() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("seed-recovery.sqlite"))
        .await
        .unwrap();
    let password = "password-for-seed-recovery";
    crate::auth::bootstrap_admin(&database, "Owner", password)
        .await
        .unwrap();
    let account_api = crate::auth::auth_router(database.clone(), &directory.path().join("key.pem"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let login = post_json(
        &account_api,
        "/v1/auth/login",
        None,
        json!({
            "username": "Owner", "password": password,
            "device": {"id":device,"name":"Test","platform":"windows"}
        }),
        StatusCode::OK,
    )
    .await;
    let token = login["access_token"].as_str().unwrap();
    let app = provider_routes().route(
        "/youtubei/v1/search",
        post(|| async { StatusCode::SERVICE_UNAVAILABLE }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = Deezer::for_local_test(listener.local_addr().unwrap());
    let provider = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let catalog = Arc::new(test_catalog(database.clone(), discovery));
    let recording = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision)
         VALUES (?,'Local track','local track',120000,'unknown',0,1)",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO device_availability SELECT id,?,?,'available',1,0 FROM users")
        .bind(device.to_string())
        .bind(&recording)
        .execute(&database)
        .await
        .unwrap();
    let api = crate::recommendations::router(
        database.clone(),
        XChaCha20Poly1305::new(&[0; 32].into()),
        catalog,
        false,
    );
    let batch = post_json(
        &api,
        "/v1/me/recommendations/streams",
        Some(token),
        json!({
            "kind":"radio","seed_kind":"recording","seed_id":recording,
            "seed_discovery_id":"99","seed_artist":"Seed"
        }),
        StatusCode::CREATED,
    )
    .await;
    let items = batch["items"].as_array().unwrap();
    assert_eq!(items[0]["recording_id"], recording);
    assert!(items
        .iter()
        .any(|item| item["recording"]["title"] == "Neighbor track"));
    let artist: String = sqlx::query_scalar(
        "SELECT a.name FROM recommendation_credits c JOIN artists a ON a.id=c.artist_id
         WHERE c.recording_id=?",
    )
    .bind(recording)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(artist, "Seed");
    provider.abort();
}
