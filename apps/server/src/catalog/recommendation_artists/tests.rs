use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::Value;
use tower::ServiceExt;

use super::*;
use crate::metadata::deezer::Deezer;

fn track(id: u32, title: &str, artist: u32, name: &str) -> Value {
    json!({"id": id, "title": title, "duration": 120, "artist": {"id": artist, "name": name}})
}

async fn post_json(
    app: &Router,
    path: &str,
    token: Option<&str>,
    body: Value,
    status: StatusCode,
) -> Value {
    let mut request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", Uuid::new_v4().to_string())
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let actual = response.status();
    let body = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(actual, status, "{value}");
    value
}

#[tokio::test]
async fn starts_an_artist_station_before_the_provider_artist_exists_locally() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("radio.sqlite"))
        .await
        .unwrap();
    let password = "password-for-radio-test";
    crate::auth::bootstrap_admin(&database, "Owner", password)
        .await
        .unwrap();
    let account_api = crate::auth::auth_router(database.clone(), &directory.path().join("key.pem"))
        .await
        .unwrap();
    let login = post_json(
        &account_api,
        "/v1/auth/login",
        None,
        json!({
            "username": "Owner", "password": password,
            "device": {"id": Uuid::new_v4(), "name": "Test", "platform": "windows"}
        }),
        StatusCode::OK,
    )
    .await;
    let token = login["access_token"].as_str().unwrap();

    let source = provider_routes();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = Deezer::for_local_test(listener.local_addr().unwrap());
    let provider = tokio::spawn(async move { axum::serve(listener, source).await.unwrap() });
    let catalog = Arc::new(test_catalog(database.clone(), discovery));
    let import_api = Router::new()
        .route(
            "/v1/catalog/discovery/artists/{provider_id}/import",
            post(super::super::metadata_api::import_artist),
        )
        .with_state(catalog);
    let path = "/v1/catalog/discovery/artists/101/import?radio=true";
    let seed = post_json(&import_api, path, Some(token), Value::Null, StatusCode::OK).await;
    assert_eq!(seed["discovery_id"], "101");
    provider.abort();
    assert_eq!(
        post_json(&import_api, path, Some(token), Value::Null, StatusCode::OK).await,
        seed
    );

    let first = post_json(
        &account_api,
        "/v1/me/recommendations/streams",
        Some(token),
        json!({
            "kind": "radio", "seed_kind": "artist", "seed_id": seed["id"],
        }),
        StatusCode::CREATED,
    )
    .await;
    let items = first["items"].as_array().unwrap();
    let mut titles: Vec<_> = items
        .iter()
        .map(|item| item["recording"]["title"].as_str().unwrap())
        .collect();
    titles.sort_unstable();
    assert_eq!(titles, ["Album track", "Neighbor track", "Top track"]);
    let album_track = items
        .iter()
        .find(|item| item["recording"]["title"] == "Album track")
        .unwrap();
    assert_eq!(album_track["recording"]["artists"][0]["name"], "Seed");
    assert_eq!(album_track["recording"]["duration_ms"], 120_000);
    assert_eq!(album_track["display"]["album_title"], "Seed album");
    assert_eq!(album_track["display"]["artwork_url"], COVER);
    assert!(items
        .iter()
        .all(|item| item["provider_source_ids"] == json!([])));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 3);
}

const COVER: &str = "https://cdn-images.dzcdn.net/images/cover/test/250x250.jpg";

#[tokio::test]
async fn refreshing_a_provider_recording_adds_missing_display_metadata() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("catalog.sqlite"))
        .await
        .unwrap();
    let mut connection = database.acquire().await.unwrap();
    let album = json!({"id": "500", "title": "Seed album", "artwork": COVER});
    let track = json!({
        "id": "12", "title": "Album track", "duration_ms": 120_000,
        "artist": {"id": "101", "name": "Seed"},
    });
    import_recording(
        &mut connection,
        serde_json::from_value(track.clone()).unwrap(),
        1,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE metadata_evidence SET value = json_set(value, '$.album_id', '500')")
        .execute(&mut *connection)
        .await
        .unwrap();

    let mut refreshed = track;
    refreshed["album"] = album;
    import_recording(
        &mut connection,
        serde_json::from_value(refreshed).unwrap(),
        2,
    )
    .await
    .unwrap();

    let evidence: Vec<String> = sqlx::query_scalar(
        "SELECT value FROM metadata_evidence WHERE kind = 'recording' AND origin = 'deezer'",
    )
    .fetch_all(&mut *connection)
    .await
    .unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&evidence[0]).unwrap(),
        json!({"discovery_id": "12", "album_id": "500", "album_title": "Seed album", "artwork_url": COVER})
    );
}

fn provider_routes() -> Router {
    Router::new()
        .route("/track/99", get(|| async {
            let mut item = track(99, "Local track", 101, "Seed");
            item["artist"]["picture_medium"] = json!(COVER);
            item["album"] = json!({"id":500,"title":"Seed album","cover_medium":COVER});
            Json(item)
        }))
        .route("/search/artist", get(|| async { Json(json!({"data":[{"id":101,"name":"Seed"}]})) }))
        .route("/artist/101", get(|| async { Json(json!({"id":101,"name":"Seed"})) }))
        .route("/artist/101/top", get(|| async {
            Json(json!({"data": [track(11, "Top track", 101, "Seed"), track(11, "Top track", 101, "Seed")]}))
        }))
        .route("/artist/101/albums", get(|| async {
            Json(json!({"data": [{"id":500,"title":"Seed album","record_type":"album","cover_medium":COVER}]}))
        }))
        .route("/album/500/tracks", get(|| async {
            Json(json!({"data": [track(12, "Album track", 101, "Seed")]}))
        }))
        .route("/artist/101/related", get(|| async {
            Json(json!({"data": [{"id":202,"name":"Neighbor"}]}))
        }))
        .route("/artist/202/top", get(|| async {
            Json(json!({"data": [track(21, "Neighbor track", 202, "Neighbor")]}))
        }))
}

fn test_catalog(database: sqlx::SqlitePool, discovery: Deezer) -> Catalog {
    Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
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
        local_identity: Default::default(),
    }
}

#[tokio::test]
async fn refresh_discovers_tracks_for_a_followed_artist_without_a_provider_identity() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("catalog.sqlite"))
        .await
        .unwrap();
    crate::auth::bootstrap_admin(&database, "Owner", "password-for-mix-test")
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO artists (id, name, sort_key, created_at) VALUES ('local', 'Seed', 'seed', 0);
         INSERT INTO followed_artists SELECT id, 'local', 1, 1, 0 FROM users;",
    )
    .execute(&database)
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = Deezer::for_local_test(listener.local_addr().unwrap());
    let provider =
        tokio::spawn(async move { axum::serve(listener, provider_routes()).await.unwrap() });
    let catalog = test_catalog(database.clone(), discovery);
    super::super::recommendation_metadata::refresh_relations(&catalog)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 3);
    let linked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM discovery_artist_identities WHERE artist_id = 'local')",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert!(!linked);
    let neighbor_tracks: Vec<String> = sqlx::query_scalar(
        "SELECT r.title FROM recommendation_artist_relations e
         JOIN recording_credits c ON c.artist_id = e.related_artist_id
         JOIN recordings r ON r.id = c.recording_id
         WHERE e.artist_id = 'local' ORDER BY r.title",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(
        neighbor_tracks,
        ["Album track", "Neighbor track", "Top track"]
    );
    let downloaded: i64 = sqlx::query_scalar("SELECT count(*) FROM device_availability")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(downloaded, 0);
    provider.abort();
}

#[tokio::test]
async fn local_radio_imports_new_tracks_before_its_first_batch() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("radio.sqlite"))
        .await
        .unwrap();
    let password = "password-for-local-radio-test";
    crate::auth::bootstrap_admin(&database, "Owner", password)
        .await
        .unwrap();
    // This regression covers an established account with sparse local history,
    // not the separate first-day eligibility gate for brand-new accounts.
    sqlx::query("UPDATE users SET created_at = 0")
        .execute(&database)
        .await
        .unwrap();
    let account_api = crate::auth::auth_router(database.clone(), &directory.path().join("key.pem"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let login = post_json(
        &account_api,
        "/v1/auth/login",
        None,
        json!({
            "username": "Owner", "password": password,
            "device": {"id": device, "name": "Test", "platform": "windows"}
        }),
        StatusCode::OK,
    )
    .await;
    let token = login["access_token"].as_str().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = Deezer::for_local_test(listener.local_addr().unwrap());
    let provider =
        tokio::spawn(async move { axum::serve(listener, provider_routes()).await.unwrap() });
    let catalog = Arc::new(test_catalog(database.clone(), discovery));
    let proposal_api = Router::new()
        .route(
            "/v1/catalog/recordings",
            post(super::super::proposals::propose_recording),
        )
        .with_state(Arc::clone(&catalog));
    let observation = json!({
        "title": "Local track", "artists": [], "duration_ms": 120000,
        "version_kind": "unknown", "provenance": "provider_observation",
        "source": {"provider": "youtube", "external_key": "abcdefghijk"}
    });
    let local = post_json(
        &proposal_api,
        "/v1/catalog/recordings",
        Some(token),
        observation.clone(),
        StatusCode::CREATED,
    )
    .await;
    let recording = local["id"].as_str().unwrap();
    assert_eq!(local["artists"], json!([]));
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO likes SELECT id, '{recording}', 1, 1, 0 FROM users;
         INSERT INTO device_availability
         SELECT id, '{device}', '{recording}', 'available', 1, 0 FROM users;"
    )))
    .execute(&database)
    .await
    .unwrap();

    let mut hint = observation;
    hint["discovery_id"] = json!("99");
    let mut wrong = hint.clone();
    wrong["duration_ms"] = json!(300000);
    post_json(
        &proposal_api,
        "/v1/catalog/recordings",
        Some(token),
        wrong,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let recovered = post_json(
        &proposal_api,
        "/v1/catalog/recordings",
        Some(token),
        hint.clone(),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(recovered["id"], local["id"]);
    assert_eq!(recovered["artists"][0]["name"], "Seed");
    assert_eq!(recovered["metadata"]["album_title"], "Seed album");
    assert_eq!(recovered["metadata"]["status"], "provider");
    assert_eq!(
        post_json(
            &proposal_api,
            "/v1/catalog/recordings",
            Some(token),
            hint,
            StatusCode::CREATED,
        )
        .await,
        recovered
    );

    // A previous import of the exact same Deezer track must not masquerade
    // as a new recommendation under its separate catalog ID.
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
    import_recording(
        &mut tx,
        serde_json::from_value(json!({
            "id": "99", "title": "Local track", "duration_ms": 120000,
            "artist": {"id": "101", "name": "Seed"}
        }))
        .unwrap(),
        now_ms().unwrap(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let api = crate::recommendations::router(
        database.clone(),
        XChaCha20Poly1305::new(&[0; 32].into()),
        catalog,
        false,
    );
    let batch = post_json(
        &api,
        "/v1/me/recommendations/streams",
        Some(token),
        json!({"kind": "radio", "seed_kind": "recording", "seed_id": recording}),
        StatusCode::CREATED,
    )
    .await;
    let items = batch["items"].as_array().unwrap();
    assert_eq!(items[0]["recording_id"], json!(recording));
    assert_eq!(
        items
            .iter()
            .filter(|item| item["recording"]["title"] == "Local track")
            .count(),
        1
    );
    for title in ["Top track", "Album track", "Neighbor track"] {
        assert!(items.iter().any(|item| item["recording"]["title"] == title));
    }

    let user_id: String = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(&database)
        .await
        .unwrap();
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
    crate::recommendations::ensure_runs(
        &mut tx,
        &crate::auth::ActiveAccount {
            user_id,
            device_id: device.to_string(),
            role: "admin".to_owned(),
        },
        Some(crate::recommendations::CollectionKind::DailyMix),
        now_ms().unwrap(),
    )
    .await
    .unwrap();
    let new_tracks: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recommendation_run_items i JOIN recommendation_runs r ON r.id = i.run_id
         WHERE r.kind = 'daily_mix' AND i.recording_id <> ?",
    )
    .bind(recording)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(new_tracks > 0);
    let user: String = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    crate::recommendations::refresh_radio_seeds(&mut tx, &user, now_ms().unwrap())
        .await
        .unwrap();
    let artwork: String = sqlx::query_scalar(
        "SELECT d.artwork FROM radio_stations s
         JOIN discovery_artist_identities d ON d.artist_id = s.seed_id
         WHERE s.user_id = ? AND s.seed_kind = 'artist'",
    )
    .bind(user)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(artwork, COVER);
    tx.commit().await.unwrap();
    provider.abort();
}

mod direct_radio;

mod seed_recovery;
mod song_radio;
