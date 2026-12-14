use super::*;

#[tokio::test]
async fn source_only_song_radio_imports_external_candidates() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("song-radio.sqlite"))
        .await
        .unwrap();
    let password = "password-for-song-radio";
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
            "device": {"id": device, "name": "Test", "platform": "windows"}
        }),
        StatusCode::OK,
    )
    .await;
    let token = login["access_token"].as_str().unwrap();
    let app = Router::new()
        .route(
            "/youtubei/v1/next",
            post(|| async {
                Json(json!({"playlistPanelVideoRenderer":{
                    "videoId":"zyxwvutsrqp",
                    "title":{"runs":[{"text":"Outside library"}]},
                    "longBylineText":{"runs":[{"text":"Other artist • Album"}]},
                    "lengthText":{"runs":[{"text":"2:00"}]}
                }}))
            }),
        )
        .route(
            "/search/track",
            get(|| async {
                Json(json!({"data":[track(31, "Outside library", 303, "Other artist")]}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = Deezer::for_local_test(listener.local_addr().unwrap());
    let provider = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let catalog = Arc::new(test_catalog(database.clone(), discovery));
    let proposal_api = Router::new()
        .route(
            "/v1/catalog/recordings",
            post(super::super::super::proposals::propose_recording),
        )
        .with_state(Arc::clone(&catalog));
    let local = post_json(
        &proposal_api,
        "/v1/catalog/recordings",
        Some(token),
        json!({
            "title":"Local track", "artists":[], "duration_ms":120000,
            "version_kind":"unknown", "provenance":"provider_observation",
            "source":{"provider":"youtube","external_key":"abcdefghijk"}
        }),
        StatusCode::CREATED,
    )
    .await;
    let recording = local["id"].as_str().unwrap();
    sqlx::query(
        "INSERT INTO device_availability
         SELECT id, ?, ?, 'available', 1, 0 FROM users",
    )
    .bind(device.to_string())
    .bind(recording)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO recommendation_track_refresh VALUES (?, ?)")
        .bind(recording)
        .bind(now_ms().unwrap() + 900_000)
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
        json!({"kind":"radio","seed_kind":"recording","seed_id":recording}),
        StatusCode::CREATED,
    )
    .await;
    let items = batch["items"].as_array().unwrap();
    assert_eq!(items[0]["recording_id"], recording);
    assert!(items
        .iter()
        .any(|item| item["recording"]["title"] == "Outside library"));
    let links: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recommendation_track_relations WHERE seed_id=?")
            .bind(recording)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(links, 1);
    provider.abort();
}
