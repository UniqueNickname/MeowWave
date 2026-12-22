use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::sync::atomic::{AtomicUsize, Ordering};
use tower::ServiceExt;

async fn configure(db: &SqlitePool, mb: bool, mc: bool, mc_priority: u8) {
    sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
        .bind(
            json!([
                {"operation":"metadata","source":"musicbrainz","enabled":mb,"priority":1},
                {"operation":"metadata","source":"monochrome","enabled":mc,"priority":mc_priority},
                {"operation":"playback","source":"youtube","enabled":true,"priority":0}
            ])
            .to_string(),
        )
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn metadata_only_plan_enforces_policy_before_cache_and_after_in_flight_requests() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("import-metadata.sqlite"))
        .await
        .unwrap();
    let password = "metadata-only synthetic password";
    crate::auth::bootstrap_admin(&db, "Owner", password)
        .await
        .unwrap();
    let peer = ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap());
    let login = crate::auth::auth_router(db.clone(), &directory.path().join("fixture.key"))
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

    let mb_calls = Arc::new(AtomicUsize::new(0));
    let mc_calls = Arc::new(AtomicUsize::new(0));
    let upstream = Router::new()
        .route("/recording", get({
            let calls = mb_calls.clone();
            move || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Json(json!({"count":1,"offset":0,"recordings":[{
                    "id":"e07866b1-3b7f-4ad6-aba0-444ad046c6c5","title":"Tune","length":125000,
                    "artist-credit":[{"name":"Fixture","artist":{"id":"45a13ac3-9f0d-4709-b127-8de4c5b05783","name":"Fixture"}}],
                    "releases":[{"id":"1570811a-ec10-4d39-80b9-8e7ffaf8c591","title":"Album","status":"Official"}]
                }]}))
            }
        }))
        .route("/search/tracks", get({
            let calls = mc_calls.clone();
            let db = db.clone();
            move || async move {
                let seq = calls.fetch_add(1, Ordering::SeqCst);
                if seq == 0 {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                }
                if seq == 2 {
                    return (StatusCode::OK, Json(json!({"tracks":[]})));
                }
                if seq == 3 { configure(&db, false, false, 2).await; }
                (StatusCode::OK, Json(json!({"tracks":[{
                    "id":"42","trackId":"42","releaseId":"55","title":"Tune","duration":125000,
                    "artistIds":["10"],"artistNames":["Fixture"]
                }]})))
            }
        }))
        .route("/releases/55", get(|| async {
            Json(json!({"releaseId":"55","releaseType":"ALBUM","title":"Album","artists":[{"artistId":"10","name":"Fixture"}],
                "tracks":[{"trackId":"42","releaseId":"55","title":"Tune","duration":125000,"artists":[{"artistId":"10","name":"Fixture"}]}]}))
        }));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let worker = tokio::spawn(async move { axum::serve(socket, upstream).await.unwrap() });
    let mb = crate::metadata::MusicBrainz::for_local_test(db.clone(), address);
    configure(&db, true, true, 0).await;
    let (_, mut catalog) =
        crate::catalog::router(db.clone(), XChaCha20Poly1305::new(&[9; 32].into()));
    let state = Arc::get_mut(&mut catalog).unwrap();
    state.metadata = Some(mb);
    state.discovery = None;
    state.bandcamp = None;
    state.netease = None;
    state.khinsider = None;
    state.monochrome = Some(crate::metadata::monochrome::Monochrome::for_local_test(
        db.clone(),
        address,
    ));
    let router = recording_routes().with_state(catalog.clone());
    let get_url = |path: &'static str| {
        let router = router.clone();
        let auth = auth.clone();
        async move {
            let response = router
                .oneshot(
                    Request::get(path)
                        .extension(peer)
                        .header(header::AUTHORIZATION, auth)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 524_288).await.unwrap())
                    .unwrap();
            (status, body)
        }
    };
    let plan_url = "/v1/catalog/import-metadata";
    assert_eq!(get_url(plan_url).await.1["ai_enabled"], false);
    sqlx::query("UPDATE ai_settings SET enabled=1,model='fixture' WHERE id=1")
        .execute(&db)
        .await
        .unwrap();
    let (_, config) = get_url(plan_url).await;
    assert_eq!(config["ai_enabled"], true);
    assert_eq!(config.as_object().unwrap().len(), 2);
    let mb_url = "/v1/catalog/import-metadata/musicbrainz?artist=Fixture&title=Tune";
    let mc_url = "/v1/catalog/import-metadata/monochrome?artist=Fixture&title=Tune";
    assert_eq!(
        get_url(plan_url).await.1["providers"],
        json!(["monochrome", "musicbrainz"])
    );
    assert_eq!(get_url(mb_url).await.1["recordings"][0]["title"], "Tune");
    assert_eq!(mb_calls.load(Ordering::SeqCst), 1);
    configure(&db, true, true, 2).await;
    assert_eq!(
        get_url(plan_url).await.1["providers"],
        json!(["musicbrainz", "monochrome"])
    );
    configure(&db, false, true, 2).await;
    assert_eq!(
        get_url(plan_url).await.1["providers"],
        json!(["monochrome"])
    );
    assert_eq!(get_url(mb_url).await.1, json!({"disabled":true}));
    assert_eq!(mb_calls.load(Ordering::SeqCst), 1);
    assert_eq!(get_url(mc_url).await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(get_url(mc_url).await.1["tracks"][0]["id"], "mc-t-42");
    assert_eq!(get_url(mc_url).await.1["tracks"], json!([]));
    assert_eq!(get_url(mc_url).await.1, json!({"disabled":true}));
    assert_eq!(get_url(plan_url).await.1["providers"], json!([]));
    assert_eq!(mc_calls.load(Ordering::SeqCst), 4);
    let response = router
        .oneshot(
            Request::post("/v1/catalog/discovery/recordings/mc-t-42/import?collection_import=true")
                .extension(peer)
                .header(header::AUTHORIZATION, auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(mc_calls.load(Ordering::SeqCst), 4);
    worker.abort();
}
