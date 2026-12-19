use super::*;
use std::sync::Arc;
const SONG: &str = r#"<div data-tralbum='{"item_type":"track","url":"https://fixture.bandcamp.com/track/song","id":42,"current":{"id":42,"band_id":25},"artist":"Artist","trackinfo":[{"track_id":42,"title":"Song","duration":136.62,"file":null}]}'></div>"#;

#[test]
fn metadata_needs_no_stream_and_checks_identity_and_host() {
    let url = Url::parse("https://fixture.bandcamp.com/track/song").unwrap();
    let page = parse::detail(SONG.as_bytes(), &url, Some("bc-t-42")).unwrap();
    assert_eq!(page.result.tracks[0].duration_ms, 136620);
    assert_eq!(page.result.tracks[0].artist.id, "bc-b-25");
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
    let app=Router::new().route("/api/bcsearch_public_api/1/autocomplete_elastic",post(||async{
    Json(serde_json::json!({"auto":{"results":[{"type":"t","name":"Song","id":42,"item_url_path":"https://fixture.bandcamp.com/track/song"}]}}))
 })).route("/track/song",get(||async{SONG}));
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
    let found = bc.discover(&query).await.unwrap();
    assert_eq!(found.tracks[0].id, "bc-t-42");
    assert_eq!(bc.discover(&exact).await.unwrap().tracks[0].title, "Song");
    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(r#"[{"operation":"metadata","source":"bandcamp","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    assert!(bc.discover(&query).await.is_err());
    assert!(bc.discover(&exact).await.is_err());
    server.abort();
}
