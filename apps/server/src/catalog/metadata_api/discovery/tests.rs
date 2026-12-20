use super::*;
use crate::metadata::khinsider::Khinsider;
use axum::{routing::get, Router};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::json;
use sqlx::SqlitePool;

fn fixture(url: &reqwest::Url) -> Result<String, MetadataError> {
    match url.path() {
        "/search" => Ok(r#"<table class="albumList"><tr><th>Album</th></tr>
          <tr><td></td><td><a href="/game-soundtracks/album/test-score">Test Score</a></td>
          <td>Console</td><td>Original</td><td>2024</td></tr></table>"#.into()),
        "/game-soundtracks/album/test-score" => Ok(r#"<div id="pageContent"><h2>Test Score</h2>
          <table id="songlist"><tr id="songlist_header"><th>CD</th><th>#</th><th>Song Name</th></tr>
          <tr><td>1</td><td>1</td><td class="songName">
          <a href="/game-soundtracks/album/test-score/theme.mp3">Test Theme</a></td><td>2:09</td></tr>
          </table></div>"#.into()),
        _ => panic!("fixture received a request other than the search or album page"),
    }
}

fn query(scope: Scope, offset: u32) -> DiscoveryQuery {
    DiscoveryQuery {
        scope,
        q: Some("Test Score".into()),
        id: None,
        offset,
    }
}

fn fixture_catalog(db: SqlitePool) -> Arc<Catalog> {
    let (router, mut catalog) =
        crate::catalog::router(db.clone(), XChaCha20Poly1305::new(&[6; 32].into()));
    drop(router);
    let state = Arc::get_mut(&mut catalog).unwrap();
    state.discovery = None;
    state.bandcamp = None;
    state.netease = None;
    state.monochrome = None;
    state.khinsider = Some(Khinsider::with_fixture(db, fixture));
    catalog
}

#[tokio::test]
async fn khinsider_only_text_search_reaches_the_catalog_and_respects_metadata_policy() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("khinsider-discovery.sqlite"))
        .await
        .unwrap();
    let catalog = fixture_catalog(db.clone());

    let result = resolve(&catalog, query(Scope::All, 0)).await.unwrap();
    assert!(!result.partial);
    assert_eq!(result.albums[0].id, "kh-a-test-score");
    assert_eq!(result.tracks[0].id, "kh-t-test-score/theme.mp3");
    assert_eq!(result.tracks[0].title, "Test Theme");

    for unsupported in [query(Scope::Artist, 0), query(Scope::Release, 24)] {
        assert!(matches!(
            resolve(&catalog, unsupported).await,
            Err(MetadataError::Unavailable)
        ));
    }

    sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
        .bind(r#"[{"operation":"metadata","source":"khinsider","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    assert!(matches!(
        resolve(&catalog, query(Scope::All, 0)).await,
        Err(MetadataError::Unavailable)
    ));
}

#[tokio::test]
async fn khinsider_albums_follow_the_configured_metadata_priority() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("metadata-order.sqlite"))
        .await
        .unwrap();
    let mut catalog = fixture_catalog(db.clone());
    let upstream = Router::new().route(
        "/api/search/get",
        get(|| async {
            Json(json!({"code":200,"result":{"albums":[{"id":25,"name":"Another album"}]}}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    Arc::get_mut(&mut catalog).unwrap().netease = Some(Arc::new(
        crate::metadata::netease::Netease::for_local_test(db.clone(), address),
    ));

    for (kh_priority, netease_priority, expected) in [
        (0, 10, ["kh-a-test-score", "ne-a-25"]),
        (10, 0, ["ne-a-25", "kh-a-test-score"]),
    ] {
        sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
            .bind(json!([
                {"operation":"metadata","source":"khinsider","enabled":true,"priority":kh_priority},
                {"operation":"metadata","source":"netease","enabled":true,"priority":netease_priority},
            ]).to_string())
            .execute(&db)
            .await
            .unwrap();
        let result = resolve(&catalog, query(Scope::Release, 0)).await.unwrap();
        assert!(!result.partial);
        assert_eq!(
            result
                .albums
                .iter()
                .map(|album| album.id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    }
    task.abort();
}
