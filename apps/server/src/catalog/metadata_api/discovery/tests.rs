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
async fn discovery_request_future_keeps_a_bounded_inline_size() {
    let database = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_lazy("sqlite::memory:")
        .unwrap();
    let catalog = fixture_catalog(database);
    let request = query(Scope::All, 0);
    let dispatch = std::mem::size_of_val(&resolve(&catalog, request.clone()));
    let cached = std::mem::size_of_val(&artist_page_cache::resolve(catalog, request));
    assert!(
        dispatch <= 1024,
        "catalog dispatch future grew to {dispatch} bytes"
    );
    assert!(
        cached <= 24 * 1024,
        "artist cache dispatcher grew to {cached} bytes"
    );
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

#[tokio::test]
async fn search_groups_verified_releases_without_rewriting_direct_routes() {
    use axum::extract::Path;
    fn dz(id: u64, title: &str, tracks: usize) -> serde_json::Value {
        let data = (0..tracks)
            .map(|i| {
                json!({"id":100+i,"title":format!("Theme {i} (Mix)"),
            "duration":120+i,"artist":{"id":1,"name":"Composer"}})
            })
            .collect::<Vec<_>>();
        json!({"id":id,"title":title,"artist":{"id":1,"name":"Composer"},"nb_tracks":tracks,
            "release_date":"2024-04-24","record_type":"album","tracks":{"data":data}})
    }
    fn mc(id: u64, count: usize) -> serde_json::Value {
        let tracks = (0..count)
            .map(|i| {
                json!({"trackId":(200+i).to_string(),"releaseId":id.to_string(),
            "title":format!("Theme {i} - Mix"),"duration":120_000+i*1_000,"discNumber":1,"trackNumber":i+1,
            "artists":[{"artistId":"2","name":"Composer"}]})
            })
            .collect::<Vec<_>>();
        json!({"releaseId":id.to_string(),"title":"A Game Original Soundtrack","releaseType":"ALBUM",
            "releaseDate":"2024-04-24","trackCount":count,"artists":[{"artistId":"2","name":"Composer"}],"tracks":tracks})
    }
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("search-cards.sqlite"))
        .await
        .unwrap();
    let mut catalog = fixture_catalog(db.clone());
    let server = Router::new()
        .route(
            "/search/album",
            get(|| async { Json(json!({"data":[dz(10,"A Game: Original Soundtrack",5)]})) }),
        )
        .route(
            "/search/releases",
            get(|| async { Json(json!({"releases":[mc(20,5),mc(21,6)]})) }),
        )
        .route(
            "/album/{id}",
            get(
                |Path(id): Path<u64>| async move { Json(dz(id, "A Game: Original Soundtrack", 5)) },
            ),
        )
        .route(
            "/album/{id}/tracks",
            get(|Path(id): Path<u64>| async move {
                Json(dz(id, "A Game: Original Soundtrack", 5)["tracks"].clone())
            }),
        )
        .route(
            "/releases/{id}",
            get(|Path(id): Path<u64>| async move { Json(mc(id, if id == 20 { 5 } else { 6 })) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let catalog_mut = Arc::get_mut(&mut catalog).unwrap();
    catalog_mut.khinsider = None;
    catalog_mut.discovery = Some(crate::metadata::deezer::Deezer::for_local_test(address));
    catalog_mut.monochrome = Some(crate::metadata::monochrome::Monochrome::for_local_test(
        db, address,
    ));
    let result = resolve(&catalog, query(Scope::Release, 0)).await.unwrap();
    assert_eq!(result.albums.len(), 2);
    assert!(result.albums.iter().any(|album| album.id == "mc-a-21"));
    let alias = if result.release_card_aliases.contains_key("10") {
        "10"
    } else {
        "mc-a-20"
    };
    assert!(result.release_card_aliases.contains_key(alias));
    let exact = resolve(
        &catalog,
        DiscoveryQuery {
            q: None,
            id: Some(alias.into()),
            scope: Scope::Release,
            offset: 0,
        },
    )
    .await
    .unwrap();
    assert_eq!(exact.albums[0].id, alias);
    task.abort();
}
