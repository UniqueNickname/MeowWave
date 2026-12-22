use super::*;
use axum::{extract::Query, routing::get, Json, Router};
use serde_json::json;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[tokio::test]
async fn public_metadata_dispatch_uses_default_policy_after_cache_and_scopes_ids() {
    let temp = tempfile::tempdir().unwrap();
    let db = crate::open_database(&temp.path().join("net.sqlite"))
        .await
        .unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let fixture = Router::new()
        .route("/api/search/get", get({
            let requests = Arc::clone(&requests);
            move |Query(query): Query<HashMap<String, String>>| {
                let requests = Arc::clone(&requests);
                async move {
                    requests.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(query["type"], "1");
                    assert_eq!(query["s"], "空の歌");
                    Json(json!({"code":200,"result":{"songCount":1,"songs":[{
                        "id":42,"name":"空の歌 (Live)","duration":180_000,"fee":1,
                        "artists":[{"id":12,"name":"名前"}],
                        "album":{"id":73,"name":"ライブ"}
                    }]}}))
                }
            }
        }))
        .route("/api/song/detail/", get(|| async {
            // Upstream may not return the requested ID.
            Json(json!({"code":200,"songs":[{
                "id":41,"name":"Wrong track","duration":180_000,"artists":[{"id":12,"name":"名前"}]
            }]}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let provider = Netease::build(db.clone(), base, false).unwrap();
    let q = DiscoveryQuery {
        q: Some("空の歌".into()),
        scope: Scope::Recording,
        id: None,
        offset: 0,
    };
    let first = provider.discover(&q).await.unwrap();
    assert_eq!(first.tracks[0].id, "ne-t-42");
    assert_eq!(first.tracks[0].title, "空の歌 (Live)");
    assert_eq!(first.tracks[0].artist.id, "ne-b-12");
    assert_eq!(first.tracks[0].album.as_ref().unwrap().id, "ne-a-73");
    assert!(first.tracks[0].album.as_ref().unwrap().artwork.is_none());

    let exact = DiscoveryQuery {
        q: None,
        scope: Scope::Recording,
        id: Some("ne-t-42".into()),
        offset: 0,
    };
    assert!(provider.discover(&exact).await.unwrap().tracks.is_empty());
    let wrong_kind = DiscoveryQuery {
        scope: Scope::Artist,
        ..exact
    };
    assert!(matches!(
        provider.discover(&wrong_kind).await,
        Err(MetadataError::Invalid)
    ));

    sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
        .bind(r#"[{"operation":"metadata","source":"netease","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    assert!(
        provider.discover(&q).await.is_ok(),
        "existing cache remains readable"
    );
    let uncached = DiscoveryQuery {
        q: Some("other".into()),
        ..q
    };
    // No live network request after submitting the admin override.
    assert!(provider.discover(&uncached).await.is_err());
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    server.abort();
}

#[test]
fn album_payload_with_short_fields_preserves_metadata_and_never_projects_media() {
    let payload = json!({
        "id":33,"name":"Song","dt":155587,"ar":[{"id":17,"name":"Artist"}],
        "al":{"id":23,"name":"Album","picUrl":"https://example.invalid/cover.png"},
        "mp3Url":"https://example.invalid/private.mp3"
    });
    let track = mapping::track(&payload).unwrap();
    assert_eq!(track.duration_ms, 155587);
    let json = serde_json::to_string(&track).unwrap();
    assert!(!json.contains("example.invalid"));
    assert_eq!(track.album.unwrap().artist.unwrap().id, "ne-b-17");
}

#[tokio::test]
async fn netease_covers_enrich_search_and_exact_lookup_respects_independent_policy() {
    const COVER: &str = "https://p2.music.126.net/abc-X==/123456.jpg";
    let temp = tempfile::tempdir().unwrap();
    let db = crate::open_database(&temp.path().join("net-art.sqlite"))
        .await
        .unwrap();
    let fixture = Router::new()
        .route("/api/search/get", get(|| async {
            Json(json!({"code":200,"result":{"songs":[
                {"id":42,"name":"Song","duration":180_000,"artists":[{"id":12,"name":"Artist"}],
                 "album":{"id":73,"name":"Edition"}},
                {"id":43,"name":"Wrong edition","duration":180_000,"artists":[{"id":12,"name":"Artist"}],
                 "album":{"id":74,"name":"Another edition"}}
            ]}}))
        }))
        .route("/api/song/detail/", get(move || async move {
            Json(json!({"code":200,"songs":[
                {"id":42,"name":"Song","duration":180_000,"album":{"id":73,"name":"Edition","picUrl":COVER}},
                {"id":43,"name":"Wrong edition","duration":180_000,"album":{"id":73,"name":"Edition","picUrl":COVER}}
            ]}))
        }))
        .route("/api/v1/album/73", get(move || async move {
            Json(json!({"code":200,"album":{"id":73,"name":"Edition","picUrl":COVER}}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = Netease::for_local_test(db.clone(), listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let query = DiscoveryQuery {
        q: Some("Artist Song".into()),
        scope: Scope::Recording,
        id: None,
        offset: 0,
    };
    let first = provider.discover(&query).await.unwrap();
    assert_eq!(
        first.tracks[0].album.as_ref().unwrap().artwork.as_deref(),
        Some(COVER)
    );
    assert!(first.tracks[1].album.as_ref().unwrap().artwork.is_none());
    assert_eq!(
        provider
            .exact_cover(Entity::Album, 73)
            .await
            .unwrap()
            .as_str(),
        COVER
    );
    assert_eq!(
        provider
            .exact_cover(Entity::Track, 42)
            .await
            .unwrap()
            .as_str(),
        COVER
    );
    assert!(provider.exact_cover(Entity::Track, 44).await.is_none());

    sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
        .bind(r#"[{"operation":"artwork","source":"netease","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    let disabled = provider.discover(&query).await.unwrap();
    assert_eq!(disabled.tracks.len(), 2);
    assert!(disabled.tracks[0].album.as_ref().unwrap().artwork.is_none());
    assert!(provider.exact_cover(Entity::Album, 73).await.is_none());

    sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
        .bind(r#"[{"operation":"metadata","source":"netease","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        provider
            .exact_cover(Entity::Album, 73)
            .await
            .unwrap()
            .as_str(),
        COVER
    );
    server.abort();
}

#[tokio::test]
async fn artist_identity_evidence_uses_confirmed_profile_releases_beyond_name_search() {
    let temp = tempfile::tempdir().unwrap();
    let db = crate::open_database(&temp.path().join("artist-release-evidence.sqlite"))
        .await
        .unwrap();
    let fixture = Router::new()
        .route("/api/search/get", get(|| async {
            Json(json!({"code":200,"result":{"albums":[
                {"id":101,"name":"Own named release","artist":{"id":12,"name":"Artist"}},
                {"id":201,"name":"Namesake release","artist":{"id":21,"name":"Artist"}}
            ]}}))
        }))
        .route("/api/artist/12", get(|| async {
            Json(json!({"code":200,"artist":{"id":12,"name":"Artist"},"hotSongs":[
                {"id":1,"name":"Song","dt":100000,"ar":[{"id":12,"name":"Artist"}],
                 "al":{"id":102,"name":"Owned album omitted by search"}},
                {"id":2,"name":"Guest appearance","dt":100000,"ar":[{"id":31,"name":"Other"},{"id":12,"name":"Artist"}],
                 "al":{"id":202,"name":"Featured on another release"}}
            ]}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = Netease::for_local_test(db, listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let artist = mapping::artist(&json!({"id":12,"name":"Artist"})).unwrap();
    let releases = provider.artist_release_candidates(&artist).await.unwrap();
    assert_eq!(
        releases
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["ne-a-101", "ne-a-102"]
    );
    server.abort();
}

#[test]
fn netease_catalog_keeps_the_local_release_day_at_published_midnight() {
    let value = json!({"id":1,"name":"Release","publishTime":1759420800000i64});
    assert_eq!(
        mapping::album(&value).unwrap().release_date.as_deref(),
        Some("2025-10-03")
    );
}

#[test]
fn scoped_album_preserves_explicit_joint_artist_without_reassigning_namesake() {
    let row = json!({"id":413087578,"name":"绝区零-Triple Threat","artist":{"id":94007859,"name":"三Z-STUDIO"},"artists":[{"id":94007859,"name":"三Z-STUDIO"},{"id":12487174,"name":"HOYO-MiX"}]});
    let owner = mapping::artist(&json!({"id":12487174,"name":"HOYO-MiX"})).unwrap();
    let unrelated = mapping::artist(&json!({"id":999,"name":"HOYO-MiX"})).unwrap();
    assert_eq!(
        mapping::album(&row).unwrap().artist.unwrap().id,
        "ne-b-94007859"
    );
    assert_eq!(
        mapping::album_for_artist(&row, &owner)
            .unwrap()
            .artist
            .unwrap()
            .id,
        "ne-b-12487174"
    );
    assert_eq!(
        mapping::album_for_artist(&row, &unrelated)
            .unwrap()
            .artist
            .unwrap()
            .id,
        "ne-b-94007859"
    );
}
