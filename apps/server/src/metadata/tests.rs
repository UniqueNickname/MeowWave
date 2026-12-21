use super::*;

impl MusicBrainz {
    pub(crate) fn for_local_test(database: SqlitePool, address: std::net::SocketAddr) -> Self {
        assert!(address.ip().is_loopback());
        let mut provider = Self::new(database, "test@example.invalid").unwrap();
        provider.base = format!("http://{address}");
        provider.http = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        provider
    }
}

#[test]
fn escapes_query_and_bounds_pagination() {
    assert_eq!(
        recording_query("Лунная волна", Some("A \"B\""), 25).unwrap(),
        "recording:\"Лунная волна\" AND artist:\"A \\\"B\\\"\""
    );
    assert!(recording_query("title", None, 501).is_err());
    assert!(recording_query("", None, 0).is_err());
    assert!(recording_query("a\nb", None, 0).is_err());
}

#[test]
fn normalizes_core_fields_without_retaining_unknown_supplemental_data() {
    let page: RecordingPage = serde_json::from_value(serde_json::json!({
        "count":1,"offset":0,"recordings":[{
            "id":"00000000-0000-0000-0000-000000000001",
            "title":"夜","length":123456,"tags":[{"name":"tag"}],
            "artist-credit":[{"name":"Artist","joinphrase":"",
                "artist":{"id":"00000000-0000-0000-0000-000000000002","name":"Artist"}}]
        }]
    }))
    .unwrap();
    assert_eq!(page.recordings[0].title, "夜");
    assert_eq!(page.recordings[0].artist_credit[0].name, "Artist");
    assert!(!serde_json::to_string(&page).unwrap().contains("tags"));
}

#[tokio::test]
async fn cache_survives_reopen_and_negative_entries_expire() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("metadata.sqlite");
    let database = crate::open_database(&path).await.unwrap();
    let provider = MusicBrainz::new(database.clone(), "test@example.invalid").unwrap();
    provider
        .store("fixture", &Some("saved"), POSITIVE_TTL)
        .await
        .unwrap();
    provider
        .store::<String>("negative", &None, NEGATIVE_TTL)
        .await
        .unwrap();
    let negative = provider
        .cached::<String>("negative", false)
        .await
        .unwrap()
        .unwrap();
    assert!(negative.data.is_none());
    sqlx::query(
        "UPDATE metadata_provider_cache SET observed_at=0, expires_at=0 WHERE cache_key='negative'",
    )
    .execute(&database)
    .await
    .unwrap();
    assert!(provider
        .cached::<String>("negative", true)
        .await
        .unwrap()
        .is_none());
    drop(provider);
    database.close().await;
    let database = crate::open_database(&path).await.unwrap();
    let provider = MusicBrainz::new(database, "test@example.invalid").unwrap();
    assert_eq!(
        provider
            .cached::<String>("fixture", false)
            .await
            .unwrap()
            .unwrap()
            .data
            .as_deref(),
        Some("saved")
    );
}

#[tokio::test]
async fn identical_concurrent_queries_share_one_request_and_503_uses_stale_cache() {
    use axum::{extract::State, routing::get, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("metadata.sqlite"))
        .await
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route(
            "/recording",
            get(|State(calls): State<Arc<AtomicUsize>>| async move {
                let count = calls.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    (
                        StatusCode::OK,
                        Json(serde_json::json!({"count":0,"offset":0,"recordings":[]})),
                    )
                } else {
                    (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({})))
                }
            }),
        )
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let provider = MusicBrainz::for_local_test(database.clone(), address);
    let (a, b) = tokio::join!(
        provider.search_recordings("Track", None, 0),
        provider.search_recordings("Track", None, 0)
    );
    assert!(a.unwrap().data.is_some());
    assert!(b.unwrap().data.is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    sqlx::query(
        "UPDATE metadata_provider_cache SET expires_at=observed_at, observed_at=observed_at-1",
    )
    .execute(&database)
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert!(
        provider
            .search_recordings("Track", None, 0)
            .await
            .unwrap()
            .stale
    );
    assert!(matches!(
        provider.search_recordings("Other", None, 0).await,
        Err(MetadataError::RateLimited)
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    task.abort();
}

#[test]
fn discovery_scopes_escape_terms_and_keep_artist_and_release_search_separate() {
    assert_eq!(
        discovery_query("A \"B\"", DiscoveryScope::Artist, 0).unwrap(),
        "artist:\"A \\\"B\\\"\""
    );
    assert_eq!(
        discovery_query("An album", DiscoveryScope::Release, 25).unwrap(),
        "release:\"An album\""
    );
    assert_eq!(
        discovery_query("Song", DiscoveryScope::All, 0).unwrap(),
        "(recording:\"Song\" OR artist:\"Song\" OR release:\"Song\")"
    );
    assert!(discovery_query("title", DiscoveryScope::All, 501).is_err());
}

#[tokio::test]
async fn transport_failure_blocks_other_requests_without_discarding_cache() {
    let dir = tempfile::tempdir().unwrap();
    let database = crate::open_database(&dir.path().join("metadata.sqlite"))
        .await
        .unwrap();
    let mut provider = MusicBrainz::new(database, "test@example.invalid").unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    provider.base = format!("http://{}", listener.local_addr().unwrap());
    provider.http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    drop(listener);
    let params = [("query", "cached".to_owned())];
    let key = serde_json::to_string(&("recording", &params[..])).unwrap();
    provider
        .store(&key, &Some("cached value"), POSITIVE_TTL)
        .await
        .unwrap();

    assert!(matches!(
        provider.get::<String>("recording", &[]).await,
        Err(MetadataError::Unavailable)
    ));
    assert!(!provider.ready_for_background());
    assert!(matches!(
        provider.get::<String>("artist", &[]).await,
        Err(MetadataError::RateLimited)
    ));
    let cached = provider.get::<String>("recording", &params).await.unwrap();
    assert_eq!(cached.data.as_deref(), Some("cached value"));
    assert!(!cached.stale);
}

#[test]
fn combined_search_can_match_words_across_artist_and_recording_fields() {
    let query = discovery_query("Creepy Nuts Mirage", DiscoveryScope::All, 0).unwrap();
    assert_eq!(
        query,
        "(recording:\"Creepy\" OR artist:\"Creepy\" OR release:\"Creepy\") AND (recording:\"Nuts\" OR artist:\"Nuts\" OR release:\"Nuts\") AND (recording:\"Mirage\" OR artist:\"Mirage\" OR release:\"Mirage\")"
    );
}

#[tokio::test]
async fn central_metadata_rule_blocks_upstream_without_removing_saved_cache() {
    use axum::{extract::State, routing::get, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("metadata.sqlite"))
        .await
        .unwrap();
    let mut provider = MusicBrainz::new(db.clone(), "fixture@example.invalid").unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let fixture = Router::new()
        .route(
            "/recording",
            get(|State(hits): State<Arc<AtomicUsize>>| async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Json("fixture response")
            }),
        )
        .with_state(requests.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    provider.base = format!("http://{}", listener.local_addr().unwrap());
    provider.http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let worker = tokio::spawn(async move {
        axum::serve(listener, fixture).await.unwrap();
    });

    let cached_query = [("query", "before".to_owned())];
    let saved = provider
        .get::<String>("recording", &cached_query)
        .await
        .unwrap();
    assert_eq!(saved.data.as_deref(), Some("fixture response"));
    let overrides = serde_json::json!([{
        "operation": "metadata", "source": "musicbrainz", "enabled": false, "priority": 0
    }])
    .to_string();
    sqlx::query("UPDATE central_source_policy SET version = 2, overrides = ? WHERE id = 1")
        .bind(overrides)
        .execute(&db)
        .await
        .unwrap();
    let miss = provider
        .get::<String>("recording", &[("query", "after".into())])
        .await;
    assert!(matches!(miss, Err(MetadataError::Unavailable)));
    let still_cached = provider
        .get::<String>("recording", &cached_query)
        .await
        .unwrap();
    assert_eq!(still_cached.data.as_deref(), Some("fixture response"));
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    worker.abort();
}
