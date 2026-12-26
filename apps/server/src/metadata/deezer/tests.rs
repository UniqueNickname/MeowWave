use super::*;

impl Deezer {
    pub(crate) fn for_local_test(address: std::net::SocketAddr) -> Self {
        assert!(address.ip().is_loopback());
        let mut provider = Self::new().unwrap();
        provider.base = format!("http://{address}");
        provider.ytm_base = provider.base.clone();
        provider.http = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        provider
    }
}

#[test]
fn maps_metadata_without_audio_or_foreign_identifiers() {
    let data = serde_json::json!({
        "id": 2505779471_u64, "title": "Прощание", "duration": 236,
        "explicit_lyrics": false, "preview": "https://example.invalid/audio.mp3",
        "contributors": [{"id":73922432,"name":"Три дня дождя"},{"id":124,"name":"Guest"},{"id":124,"name":"Guest"}],
        "artist": {"id": 73922432, "name": "Три дня дождя", "nb_fan": 1234, "nb_album": 19, "picture_medium": "https://cdn-images.dzcdn.net/images/artist/abc/250x250.jpg"},
        "album": {"id": 502275921, "title": "melancholia", "release_date": "2023-10-20", "record_type": "single", "cover_medium": "https://evil.invalid/image.jpg"}
    });
    let candidate = track(&data, None).unwrap();
    assert_eq!(candidate.id, "2505779471");
    assert_eq!(candidate.duration_ms, 236000);
    assert_eq!(candidate.explicit, Some(false));
    let credits = candidate.contributors.as_ref().unwrap();
    assert_eq!(credits.len(), 2);
    assert_eq!(credits[1].name, "Guest");
    assert!(candidate.artist.artwork.is_some());
    assert_eq!(candidate.artist.release_count, Some(19));
    assert_eq!(
        candidate.album.as_ref().unwrap().release_date.as_deref(),
        Some("2023-10-20")
    );
    assert_eq!(
        candidate.album.as_ref().unwrap().release_type.as_deref(),
        Some("single")
    );
    assert!(candidate.album.as_ref().unwrap().artwork.is_none());
    let json = serde_json::to_string(&candidate).unwrap();
    assert!(!json.contains("preview"));
    assert!(!json.contains("fan_count"));
    assert!(!json.contains("evil.invalid"));
}

#[test]
fn combines_cover_only_for_the_same_provider_edition() {
    let cover = "https://cdn-images.dzcdn.net/images/cover/example/250x250.jpg";
    let fallback = super::mapping::album(
        &serde_json::json!({"id": 42, "title": "Album", "cover": cover}),
        None,
    )
    .unwrap();
    let mut row = serde_json::json!({
        "id": 100, "title": "Song", "duration": 180,
        "artist": {"id":1, "name":"Artist"},
        "album": {"id":42, "title":"Album"}
    });
    assert_eq!(
        track(&row, Some(&fallback))
            .unwrap()
            .album
            .unwrap()
            .artwork
            .as_deref(),
        Some(cover)
    );

    row["album"]["id"] = serde_json::json!(43);
    assert!(track(&row, Some(&fallback))
        .unwrap()
        .album
        .unwrap()
        .artwork
        .is_none());
}

#[test]
fn validates_queries_and_provider_ids() {
    let query = DiscoveryQuery {
        q: None,
        scope: Scope::Release,
        id: Some("../track/1".into()),
        offset: 0,
    };
    assert!(query.validate().is_err());
    assert!(DiscoveryQuery {
        id: Some("123".into()),
        ..query
    }
    .validate()
    .is_ok());
}

#[tokio::test]
async fn parallel_catalog_search_is_cached_and_provider_errors_are_not_empty_successes() {
    use axum::{extract::State, routing::get, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let calls = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route(
            "/search/{kind}",
            get(|State(calls): State<Arc<AtomicUsize>>| async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Json(serde_json::json!({"data": [], "total": 0}))
            }),
        )
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut provider = Deezer::new().unwrap();
    provider.base = format!("http://{address}");
    provider.http = Client::new();
    let query = || DiscoveryQuery {
        q: Some("Artist".into()),
        scope: Scope::All,
        id: None,
        offset: 0,
    };
    let (left, right) = tokio::join!(provider.discover(query()), provider.discover(query()));
    assert!(!left.unwrap().partial);
    assert!(!right.unwrap().partial);
    assert!(!provider.discover(query()).await.unwrap().partial);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    task.abort();
}

#[tokio::test]
async fn recording_details_include_distinct_contributors() {
    use axum::{routing::get, Json, Router};

    let app = Router::new()
        .route(
            "/track/789",
            get(|| async {
                Json(serde_json::json!({
                    "id": 789, "title": "Song", "duration": 180,
                    "artist": {"id": 1, "name": "First"},
                    "contributors": [
                        {"id": 1, "name": "First"},
                        {"id": 2, "name": "Second"}
                    ]
                }))
            }),
        )
        .route(
            "/track/790",
            get(|| async {
                Json(serde_json::json!({
                    "id": 790, "title": "Incomplete", "duration": 180,
                    "artist": {"id": 1, "name": "First"}
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut provider = Deezer::new().unwrap();
    provider.base = format!("http://{address}");
    provider.http = Client::new();
    let result = provider
        .discover(DiscoveryQuery {
            q: None,
            scope: Scope::Recording,
            id: Some("789".into()),
            offset: 0,
        })
        .await
        .unwrap();
    assert!(!result.partial);
    assert_eq!(result.artists.len(), 2);
    assert_eq!(result.artists[0].name, "First");
    assert_eq!(result.artists[1].name, "Second");
    let incomplete = provider
        .discover(DiscoveryQuery {
            q: None,
            scope: Scope::Recording,
            id: Some("790".into()),
            offset: 0,
        })
        .await
        .unwrap();
    assert!(incomplete.partial);
    assert_eq!(incomplete.tracks.len(), 1);
    assert!(incomplete.tracks[0].contributors.is_none());
    task.abort();
}

#[tokio::test]
async fn artist_page_keeps_popularity_order_and_loads_every_release_page() {
    use axum::{extract::Query, routing::get, Json, Router};

    let app = Router::new()
        .route(
            "/artist/123",
            get(|| async { Json(serde_json::json!({"id": 123, "name": "Artist"})) }),
        )
        .route(
            "/artist/123/albums",
            get(|Query(params): Query<HashMap<String, u32>>| async move {
                assert_eq!(params["limit"], ARTIST_RELEASE_PAGE);
                match params["index"] {
                    0 => Json(serde_json::json!({
                        "data": [{"id": 1, "title": "Single", "record_type": "single"}],
                        "next": "https://example.invalid/next"
                    })),
                    100 => Json(serde_json::json!({
                        "data": [
                            {"id": 1, "title": "Single", "record_type": "single"},
                            {"id": 2, "title": "EP", "record_type": "ep"},
                            {"id": 3, "title": "Album", "record_type": "album"}
                        ]
                    })),
                    _ => panic!("unexpected album offset"),
                }
            }),
        )
        .route(
            "/artist/123/top",
            get(|Query(params): Query<HashMap<String, u32>>| async move {
                assert_eq!(params["limit"], 10);
                let tracks = (1..=12)
                    .rev()
                    .map(|id| {
                        serde_json::json!({
                            "id": id, "title": format!("Track {id}"), "duration": 180,
                            "artist": {"id": 123, "name": "Artist"}
                        })
                    })
                    .collect::<Vec<_>>();
                Json(serde_json::json!({"data": tracks}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut provider = Deezer::new().unwrap();
    provider.base = format!("http://{address}");
    provider.http = Client::new();
    let result = provider
        .discover(DiscoveryQuery {
            q: None,
            scope: Scope::Artist,
            id: Some("123".into()),
            offset: 0,
        })
        .await
        .unwrap();
    assert!(!result.partial);
    assert_eq!(result.tracks.len(), 10);
    assert_eq!(result.tracks[0].id, "12");
    assert_eq!(result.tracks[9].id, "3");
    assert_eq!(result.albums.len(), 3);
    assert_eq!(result.albums[0].release_type.as_deref(), Some("single"));
    assert_eq!(result.albums[1].release_type.as_deref(), Some("ep"));
    assert_eq!(result.albums[2].release_type.as_deref(), Some("album"));
    task.abort();
}

#[tokio::test]
async fn youtube_outage_is_shared_by_seeds_without_blocking_deezer() {
    use axum::{extract::State, http::StatusCode, routing::get, routing::post, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let calls = Arc::new(AtomicUsize::new(0));
    let unavailable = |State(calls): State<Arc<AtomicUsize>>| async move {
        calls.fetch_add(1, Ordering::SeqCst);
        StatusCode::SERVICE_UNAVAILABLE
    };
    let app = Router::new()
        .route("/youtubei/v1/next", post(unavailable))
        .route("/youtubei/v1/search", post(unavailable))
        .route(
            "/search/track",
            get(|| async { Json(serde_json::json!({"data": []})) }),
        )
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = Deezer::for_local_test(listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    assert!(matches!(
        provider
            .ytm_radio(Some("abcdefghijk"), Some("Artist"), "First", None)
            .await,
        Err(MetadataError::Unavailable)
    ));
    assert!(!provider.ytm_ready());
    assert!(matches!(
        provider
            .ytm_radio(Some("zyxwvutsrqp"), Some("Other"), "Second", None)
            .await,
        Err(MetadataError::RateLimited)
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let result = provider
        .discover(DiscoveryQuery {
            q: Some("Other".into()),
            scope: Scope::Recording,
            id: None,
            offset: 0,
        })
        .await
        .unwrap();
    assert!(!result.partial);
    assert!(provider.ready_for_background());
    task.abort();
}

#[tokio::test]
async fn deezer_endpoint_error_does_not_open_provider_circuit() {
    use axum::{routing::get, Json, Router};

    let app = Router::new()
        .route(
            "/artist/1/radio",
            get(|| async { Json(serde_json::json!({"error":{"code":800}})) }),
        )
        .route(
            "/search/track",
            get(|| async { Json(serde_json::json!({"data": []})) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = Deezer::for_local_test(listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    assert!(provider.get("/artist/1/radio", None, 0, 10).await.is_err());
    assert!(provider.ready_for_background());
    assert!(provider
        .get("/search/track", Some("Song"), 0, 10)
        .await
        .is_ok());
    task.abort();
}

#[tokio::test]
async fn disabling_deezer_preserves_projected_cache_but_stops_new_http() {
    use axum::{extract::State, routing::get, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("metadata.sqlite"))
        .await
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/search/track", get(|State(calls): State<Arc<AtomicUsize>>| async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Json(serde_json::json!({"data":[{"id":123,"title":"Song","artist":{"id":1,"name":"Artist"},"duration":100}]}))
        }))
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut provider = Deezer::for_local_test(listener.local_addr().unwrap());
    provider.database = Some(db.clone());
    let worker = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let query = || DiscoveryQuery {
        q: Some("First".into()),
        scope: Scope::Recording,
        id: None,
        offset: 0,
    };
    let warm = provider.discover(query()).await.unwrap();
    assert_eq!(warm.tracks[0].id, "123");
    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(r#"[{"source":"deezer","operation":"metadata","enabled":false,"priority":100}]"#)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        provider.discover(query()).await.unwrap().tracks[0].id,
        "123"
    );
    let miss = provider
        .discover(DiscoveryQuery {
            q: Some("Second".into()),
            scope: Scope::Recording,
            id: None,
            offset: 0,
        })
        .await;
    assert!(matches!(miss, Err(MetadataError::Unavailable)));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(!provider.available_for_background().await);
    worker.abort();
}

#[tokio::test]
async fn bounded_album_evidence_requires_all_tracks_and_unique_ids() {
    use axum::{
        extract::{Path, Query},
        routing::get,
        Json, Router,
    };
    use serde_json::json;
    use std::collections::HashMap;
    let router = Router::new().route("/album/{id}", get(
        |Path(id): Path<u64>, Query(params): Query<HashMap<String, usize>>| async move {
            let limit = *params.get("limit").unwrap();
            let tracks: Vec<_> = (0..110.min(limit)).map(|i| {
                let track = if id == 3 && i == 109 { 0 } else { i };
                json!({"id":100+track,"title":format!("Movement {i}"),"duration":100+i,"artist":{"id":22,"name":"Composer"}})
            }).collect();
            Json(json!({"id":id,"title":"A Long Soundtrack","artist":{"id":22,"name":"Composer"},
                "release_date":"2024-04-24","record_type":"album","nb_tracks":110,"tracks":{"data":tracks}}))
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let serving = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = Deezer::for_local_test(address);
    let owner = DiscoveryArtist {
        id: "22".into(),
        name: "Composer".into(),
        artwork: None,
        release_count: None,
    };
    assert!(client
        .artist_release_evidence("2", &owner, false, false, 100)
        .await
        .unwrap()
        .is_none());
    let evidence = client
        .artist_release_evidence("2", &owner, false, false, 150)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(evidence.tracks.len(), 110);
    assert_eq!(evidence.tracks[109].position, (1, 110));
    assert!(client
        .artist_release_evidence("3", &owner, false, false, 150)
        .await
        .unwrap()
        .is_none());
    serving.abort();
}
