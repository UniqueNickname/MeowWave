use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
const SONG: &str = r#"<div data-tralbum='{"item_type":"track","url":"https://fixture.bandcamp.com/track/song","id":42,"art_id":99,"current":{"id":42,"band_id":25},"artist":"Artist","trackinfo":[{"track_id":42,"title":"Song","duration":136.62,"file":null}]}'></div>"#;

#[test]
fn metadata_needs_no_stream_and_checks_identity_and_host() {
    let url = Url::parse("https://fixture.bandcamp.com/track/song").unwrap();
    let page = parse::detail(SONG.as_bytes(), &url, Some("bc-t-42")).unwrap();
    assert_eq!(page.result.tracks[0].duration_ms, 136620);
    assert_eq!(page.result.tracks[0].artist.id, "bc-b-25");
    assert_eq!(
        page.cover.unwrap().as_str(),
        "https://f4.bcbits.com/img/a0000000099_9.jpg"
    );
    assert!(parse::detail(SONG.as_bytes(), &url, Some("bc-t-41")).is_err());
    for raw in [
        "http://fixture.bandcamp.com/track/song",
        "https://evil.example/track/song",
        "https://a.b.bandcamp.com/track/song",
        "https://fixture.bandcamp.com/track/song?x=y",
        "https://user@fixture.bandcamp.com/track/song",
    ] {
        assert!(parse::kind(&Url::parse(raw).unwrap()).is_none());
    }
}

#[tokio::test]
async fn exact_lookup_only_follows_observed_pages_and_rechecks_policy() {
    use axum::{
        routing::{get, post},
        Json, Router,
    };
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("test.sqlite"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut bc = Bandcamp::new(db.clone()).unwrap();
    bc.fixture = Some(Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap());
    let bc = Arc::new(bc);
    let slow_requested = Arc::new(AtomicBool::new(false));
    let slow_fixture = slow_requested.clone();
    let app = Router::new()
        .route("/api/bcsearch_public_api/1/autocomplete_elastic", post(|| async {
            Json(serde_json::json!({"auto":{"results":[
                {"type":"t","name":"Song","id":42,"item_url_path":"https://fixture.bandcamp.com/track/song"},
                {"type":"t","name":"Slow","id":43,"item_url_path":"https://fixture.bandcamp.com/track/slow"}
            ]}}))
        }))
        .route("/track/song", get(|| async { SONG }))
        .route("/track/slow", get(move || {
            let slow_fixture = slow_fixture.clone();
            async move {
                slow_fixture.store(true, Ordering::SeqCst);
                std::future::pending::<String>().await
            }
        }));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let exact = DiscoveryQuery {
        q: None,
        scope: Scope::Recording,
        id: Some("bc-t-42".into()),
        offset: 0,
    };
    let query = DiscoveryQuery {
        q: Some("Artist Song".into()),
        scope: Scope::Recording,
        id: None,
        offset: 0,
    };
    assert!(bc.discover(&exact).await.unwrap().tracks.is_empty());
    assert!(bc.exact_cover(Entity::Track, "bc-t-42").await.is_none());
    // Use the ordinary interactive search budget, which is still shorter than
    // the HTTP timeout. The stalled detail must be cancelled and the verified
    // result persisted before the outer deadline.
    let found = bc
        .discover_with_budget(&query, Duration::from_secs(10))
        .await
        .unwrap();
    assert!(slow_requested.load(Ordering::SeqCst));
    assert!(found.partial);
    assert_eq!(found.tracks.len(), 1);
    assert_eq!(found.tracks[0].id, "bc-t-42");
    assert_eq!(bc.discover(&exact).await.unwrap().tracks[0].title, "Song");
    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(r#"[{"operation":"metadata","source":"bandcamp","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    assert!(bc.discover(&query).await.is_err());
    assert!(bc.discover(&exact).await.is_err());
    assert_eq!(
        bc.exact_cover(Entity::Track, "bc-t-42")
            .await
            .unwrap()
            .path(),
        "/img/a0000000099_9.jpg"
    );
    assert!(bc.exact_cover(Entity::Track, "42").await.is_none());
    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(r#"[{"operation":"artwork","source":"bandcamp","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    assert!(bc.exact_cover(Entity::Track, "bc-t-42").await.is_none());
    assert!(!bc.discover(&exact).await.unwrap().tracks.is_empty());
    server.abort();
}

#[test]
fn artist_and_album_keep_only_verified_release_and_track_links() {
    let artist = br#"<meta property="og:image" content="https://f4.bcbits.com/img/0000000628_23.jpg"><div data-band='{"id":25,"name":"Artist"}' data-client-items='[{"type":"album","id":22,"title":"Release","page_url":"/album/release","band_id":25,"art_id":302},{"type":"album","id":23,"title":"Other","page_url":"/album/other","band_id":26}]'></div>"#;
    let url = Url::parse("https://fixture.bandcamp.com/music").unwrap();
    let page = parse::detail(artist, &url, Some("bc-b-25")).unwrap();
    assert_eq!(page.result.albums.len(), 1);
    assert_eq!(
        page.result.artists[0].artwork.as_deref(),
        Some("https://f4.bcbits.com/img/0000000628_9.jpg")
    );
    assert_eq!(
        page.result.albums[0].artwork.as_deref(),
        Some("https://f4.bcbits.com/img/a0000000302_9.jpg")
    );
    let album = br#"<div data-band='{"id":25,"name":"Artist"}' data-tralbum='{"item_type":"album","url":"https://fixture.bandcamp.com/album/release","id":22,"art_id":302,"current":{"id":22,"band_id":25,"title":"Release","release_date":"14 Mar 2011 00:00:00 GMT"},"artist":"Artist","trackinfo":[{"track_id":42,"title":"Song","title_link":"/track/song","duration":136.62},{"track_id":43,"title":"Other","title_link":"https://other.bandcamp.com/track/song","duration":132}]}'></div>"#;
    let location = Url::parse(&page.locators["bc-a-22"]).unwrap();
    let release = parse::detail(album, &location, Some("bc-a-22")).unwrap();
    assert_eq!(
        release.result.albums[0].release_date.as_deref(),
        Some("2011-03-14")
    );
    assert_eq!(release.result.tracks.len(), 1);
    assert_eq!(release.result.tracks[0].id, "bc-t-42");
    assert_eq!(
        release.result.tracks[0].album.as_ref().unwrap().artwork,
        page.result.albums[0].artwork
    );
    assert!(release.result.partial);
}

#[test]
fn bandcamp_search_uses_only_validated_public_thumbnails() {
    let response = br#"{"auto":{"results":[
        {"type":"b","id":25,"name":"Artist","item_url_root":"https://fixture.bandcamp.com","img":"https://f4.bcbits.com/img/0000000628_23.jpg"},
        {"type":"a","id":22,"name":"Release","band_id":25,"band_name":"Artist","item_url_path":"https://fixture.bandcamp.com/album/release","art_id":302,"img":"https://f4.bcbits.com/img/0000000302_2.jpg"},
        {"type":"a","id":23,"name":"Another album","band_id":25,"band_name":"Artist","item_url_path":"https://fixture.bandcamp.com/album/another","img":"https://third-party.example/img/a123_2.jpg"}
    ]}}"#;
    let result = parse::hints(response, Scope::All, "Artist").unwrap().result;
    assert_eq!(
        result.artists[0].artwork.as_deref(),
        Some("https://f4.bcbits.com/img/0000000628_9.jpg")
    );
    assert_eq!(
        result.albums[0].artwork.as_deref(),
        Some("https://f4.bcbits.com/img/a0000000302_9.jpg")
    );
    assert_eq!(result.albums[1].artwork, None);
}
