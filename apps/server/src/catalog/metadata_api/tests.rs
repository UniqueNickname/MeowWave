use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use tower::ServiceExt;

#[tokio::test]
async fn authenticated_catalog_reads_do_not_consume_import_quota() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("metadata.sqlite"))
        .await
        .unwrap();
    let password = "password-for-metadata-quota-test";
    crate::auth::bootstrap_admin(&database, "Owner", password)
        .await
        .unwrap();
    let auth = crate::auth::auth_router(database.clone(), &directory.path().join("key.pem"))
        .await
        .unwrap();
    let peer = ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap());
    let login = auth
        .oneshot(
            Request::post("/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(peer)
                .body(Body::from(
                    json!({
                        "username": "Owner", "password": password,
                        "device": {"id": Uuid::new_v4(), "name": "Test", "platform": "windows"}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let body = to_bytes(login.into_body(), 64 * 1024).await.unwrap();
    let login: Value = serde_json::from_slice(&body).unwrap();
    let token = login["access_token"].as_str().unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );

    let calls = Arc::new(AtomicUsize::new(0));
    let source = Router::new()
        .route("/album/789", get(|| async {
            Json(json!({"id":789,"title":"Long album","artist":{"id":1,"name":"Artist"}}))
        }))
        .route("/album/789/tracks", get(|| async {
            let tracks: Vec<_> = (1..=15).map(|id| json!({
                "id":id,"title":format!("Song {id}"),"duration":180,"artist":{"id":1,"name":"Artist"}
            })).collect();
            Json(json!({"data":tracks}))
        }))
        .route("/album/123", get(|| async {
            Json(json!({"id":123,"title":"Album","artist":{"id":1,"name":"Artist"}}))
        }))
        .route("/album/123/tracks", get({
            let calls = Arc::clone(&calls);
            move || {
                let calls = Arc::clone(&calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"data":[{"id":456,"title":"Song","duration":180,"artist":{"id":1,"name":"Artist"}}]}))
                }
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = crate::metadata::deezer::Deezer::for_local_test(listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, source).await.unwrap() });
    let catalog = Arc::new(Catalog {
        artist_evidence_flight: Default::default(),
        database,
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        bandcamp: None,
        netease: None,
        monochrome: None,
        khinsider: None,
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        metadata: None,
        discovery: Some(discovery),
        artwork: None,
    });
    let peer = "127.0.0.1:1234".parse().unwrap();
    let album_api = recording_routes().with_state(catalog.clone());
    let request = || {
        Request::post("/v1/catalog/discovery/albums/789/import-recordings")
            .extension(ConnectInfo(peer))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap()
    };
    let response = album_api.clone().oneshot(request()).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body:?}");
    let rows: Vec<Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(rows.len(), 15);
    assert_eq!(rows[0]["title"], "Song 1");
    assert_eq!(rows[14]["title"], "Song 15");
    for _ in 0..9 {
        charge_import(&catalog, peer, &headers).await.unwrap();
    }
    assert!(matches!(
        charge_import(&catalog, peer, &headers).await,
        Err(AuthFailure::RateLimited(_))
    ));
    assert_eq!(
        album_api.oneshot(request()).await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    let api = Router::new()
        .route("/discovery", get(discover))
        .with_state(catalog);
    for _ in 0..65 {
        let response = api
            .clone()
            .oneshot(
                Request::get("/discovery?scope=release&id=123")
                    .extension(ConnectInfo(peer))
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let response = api
        .oneshot(
            Request::get("/discovery?scope=release&id=123")
                .extension(ConnectInfo(peer))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    task.abort();
}

#[tokio::test]
async fn explicit_authenticated_refresh_queues_once_without_waiting_for_the_provider() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("refresh.sqlite"))
        .await
        .unwrap();
    let password = "metadata request fixture password";
    crate::auth::bootstrap_admin(&db, "Owner", password)
        .await
        .unwrap();
    let peer = ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap());
    let auth = crate::auth::auth_router(db.clone(), &root.path().join("key"))
        .await
        .unwrap();
    let response = auth
        .oneshot(
            Request::post("/v1/auth/login")
                .extension(peer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"Owner","password":password,
            "device":{"id":Uuid::new_v4(),"name":"Fixture","platform":"windows"}})
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let login: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    let token = login["access_token"].as_str().unwrap();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision) VALUES(?,'Fixture','fixture','unknown',0,1)")
        .bind(id.to_string()).execute(&db).await.unwrap();
    let (router, mut catalog) =
        crate::catalog::router(db.clone(), XChaCha20Poly1305::new(&[6; 32].into()));
    drop(router);
    // A listener with no HTTP handlers would stall or fail an unintended
    // upstream request. The explicit route only schedules the durable job.
    let unused = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    Arc::get_mut(&mut catalog).unwrap().metadata = Some(
        crate::metadata::MusicBrainz::for_local_test(db.clone(), unused.local_addr().unwrap()),
    );
    let api = Router::new()
        .route(
            "/v1/catalog/recordings/{id}/metadata/refresh",
            axum::routing::post(refresh_recording),
        )
        .with_state(catalog);
    for authenticated in [false, true, true] {
        let request =
            Request::post(format!("/v1/catalog/recordings/{id}/metadata/refresh")).extension(peer);
        let request = if authenticated {
            request.header(header::AUTHORIZATION, format!("Bearer {token}"))
        } else {
            request
        };
        let response = api
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            if authenticated {
                StatusCode::ACCEPTED
            } else {
                StatusCode::UNAUTHORIZED
            }
        );
        if authenticated {
            let payload: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1024).await.unwrap())
                    .unwrap();
            assert_eq!(payload["status"], "pending");
            assert!(payload["observed_at"].is_null());
        }
    }
    let queue: (i64, i64) = sqlx::query_as("SELECT count(*),max(attempt) FROM metadata_enrichment")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(queue, (1, 0));
}

#[tokio::test]
async fn imported_recording_and_release_do_not_require_external_providers() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("metadata.sqlite"))
        .await
        .unwrap();
    let password = "disabled provider lookup fixture";
    crate::auth::bootstrap_admin(&db, "Owner", password)
        .await
        .unwrap();
    let peer = ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap());
    let login = crate::auth::auth_router(db.clone(), &root.path().join("fixture-key"))
        .await
        .unwrap()
        .oneshot(
            Request::post("/v1/auth/login")
                .extension(peer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "username":"Owner","password":password,
                        "device":{"id":Uuid::new_v4(),"name":"Fixture","platform":"windows"}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let data: Value =
        serde_json::from_slice(&to_bytes(login.into_body(), 65_536).await.unwrap()).unwrap();
    let auth = format!("Bearer {}", data["access_token"].as_str().unwrap());

    let group = Uuid::new_v4();
    let release = Uuid::new_v4();
    let mbid = Uuid::new_v4();
    let recording = super::super::recommendation_artists::discovery_recording_id("123");
    sqlx::query("INSERT INTO release_groups(id,title,sort_key,type,date_precision,created_at) VALUES(?,'Release','release','album','unknown',0)")
        .bind(group.to_string()).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO releases(id,group_id,title,date_precision,revision) VALUES(?,?,'Release','unknown',1)")
        .bind(release.to_string()).bind(group.to_string()).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO catalog_external_ids(provider,entity_kind,external_id,release_id) VALUES('musicbrainz','release',?,?)")
        .bind(mbid.to_string()).bind(release.to_string()).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision) VALUES(?,'Song','song','unknown',0,1)")
        .bind(&recording).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO metadata_evidence(id,kind,entity_id,field,value,origin,confidence,observed_at) VALUES(?,'recording',?,'metadata',?,'deezer',1,0)")
        .bind(Uuid::new_v4().to_string()).bind(&recording).bind(r#"{"discovery_id":"123"}"#)
        .execute(&db).await.unwrap();
    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(
            r#"[
           {"source":"musicbrainz","operation":"metadata","enabled":false,"priority":100},
           {"source":"deezer","operation":"metadata","enabled":false,"priority":100}
        ]"#,
        )
        .execute(&db)
        .await
        .unwrap();

    let (router, mut catalog) = crate::catalog::router(db, XChaCha20Poly1305::new(&[4; 32].into()));
    drop(router);
    let state = Arc::get_mut(&mut catalog).unwrap();
    state.metadata = None;
    state.discovery = None;
    let api = Router::new()
        .route("/release/{id}", axum::routing::post(import_release))
        .route("/recording/{id}", axum::routing::post(import_recording))
        .with_state(catalog);
    for (path, key, expected) in [
        (
            format!("/release/{mbid}"),
            "release_id",
            release.to_string(),
        ),
        ("/recording/123".into(), "id", recording),
    ] {
        let response = api
            .clone()
            .oneshot(
                Request::post(&path)
                    .extension(peer)
                    .header(header::AUTHORIZATION, &auth)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let data: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65_536).await.unwrap()).unwrap();
        assert_eq!(data[key], expected);
    }
    let miss = api
        .oneshot(
            Request::post("/recording/124")
                .extension(peer)
                .header(header::AUTHORIZATION, auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(miss.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn scoped_providers_and_deezer_recordings_with_equal_numbers_stay_distinct() {
    use crate::catalog::recommendation_artists::{discovery_recording_id, import_recording};
    use crate::metadata::deezer::{DiscoveryArtist, DiscoveryTrack};
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("catalog.sqlite"))
        .await
        .unwrap();
    let mut tx = db.begin().await.unwrap();
    for (id, artist, origin) in [
        ("42", "25", "deezer"),
        ("bc-t-42", "bc-b-25", "bandcamp"),
        ("ne-t-42", "ne-b-25", "netease"),
    ] {
        let track = DiscoveryTrack {
            id: id.into(),
            title: "Song".into(),
            artist: DiscoveryArtist {
                id: artist.into(),
                name: "Artist".into(),
                artwork: None,
                release_count: None,
            },
            contributors: Some(vec![]),
            album: None,
            duration_ms: 136000,
            explicit: None,
            search_aliases: None,
        };
        import_recording(&mut tx, track, 1).await.unwrap();
        let projected:(String,String)=sqlx::query_as("SELECT json_extract(m.metadata,'$.discovery_id'), e.origin FROM catalog_track_metadata m JOIN metadata_evidence e ON e.entity_id=m.recording_id WHERE m.recording_id=?")
            .bind(discovery_recording_id(id)).fetch_one(&mut *tx).await.unwrap();
        assert_eq!(projected, (id.into(), origin.into()));
    }
    let artists: i64 =
        sqlx::query_scalar("SELECT COUNT(DISTINCT artist_id) FROM discovery_artist_identities")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(artists, 3);
}

#[tokio::test]
async fn netease_is_searchable_through_catalog_discovery_without_deezer() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("netease.sqlite"))
        .await
        .unwrap();
    let password = "netease router fixture";
    crate::auth::bootstrap_admin(&db, "Owner", password)
        .await
        .unwrap();
    let peer = ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap());
    let login = crate::auth::auth_router(db.clone(), &root.path().join("key"))
        .await
        .unwrap()
        .oneshot(
            Request::post("/v1/auth/login")
                .extension(peer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "username":"Owner","password":password,
                        "device":{"id":Uuid::new_v4(),"name":"Fixture","platform":"windows"}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let login: Value =
        serde_json::from_slice(&to_bytes(login.into_body(), 65_536).await.unwrap()).unwrap();
    let auth = format!("Bearer {}", login["access_token"].as_str().unwrap());
    sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
        .bind(r#"[{"operation":"metadata","source":"deezer","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    let upstream = Router::new().route(
        "/api/search/get",
        get(|| async {
            Json(json!({"code":200,"result":{"songs":[{
                "id":100,"name":"An English Title","duration":180_000,
                "artists":[{"id":200,"name":"Example Artist"}]
            }]}}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = crate::metadata::netease::Netease::for_local_test(
        db.clone(),
        listener.local_addr().unwrap(),
    );
    let task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let (unused, mut catalog) = crate::catalog::router(db, XChaCha20Poly1305::new(&[5; 32].into()));
    drop(unused);
    let state = Arc::get_mut(&mut catalog).unwrap();
    state.bandcamp = None;
    state.monochrome = None;
    state.khinsider = None;
    state.netease = Some(Arc::new(provider));
    let response = recording_routes()
        .with_state(catalog)
        .oneshot(
            Request::get("/v1/catalog/discovery?q=Example%20Artist")
                .extension(peer)
                .header(header::AUTHORIZATION, auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let data: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65_536).await.unwrap()).unwrap();
    assert_eq!(data["partial"], false);
    assert_eq!(data["tracks"].as_array().unwrap().len(), 1);
    assert_eq!(data["tracks"][0]["id"], "ne-t-100");
    assert_eq!(data["tracks"][0]["artist"]["name"], "Example Artist");
    task.abort();
}

mod artist_discography_endpoint;
