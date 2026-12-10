use super::*;

#[test]
fn maps_metadata_without_audio_or_foreign_identifiers() {
    let data = serde_json::json!({
        "id": 2505779471_u64, "title": "Прощание", "duration": 236,
        "explicit_lyrics": false, "preview": "https://example.invalid/audio.mp3",
        "artist": {"id": 73922432, "name": "Три дня дождя", "nb_fan": 1234, "nb_album": 19, "picture_medium": "https://cdn-images.dzcdn.net/images/artist/abc/250x250.jpg"},
        "album": {"id": 502275921, "title": "melancholia", "release_date": "2023-10-20", "record_type": "single", "cover_medium": "https://evil.invalid/image.jpg"}
    });
    let candidate = track(&data, None).unwrap();
    assert_eq!(candidate.id, "2505779471");
    assert_eq!(candidate.duration_ms, 236000);
    assert_eq!(candidate.explicit, Some(false));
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
    assert!(!provider.discover(query()).await.unwrap().partial);
    assert!(!provider.discover(query()).await.unwrap().partial);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    task.abort();
}
