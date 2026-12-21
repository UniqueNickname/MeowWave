use axum::{routing::get, Json, Router};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::{json, Value};

use super::*;
use crate::catalog::artwork::discovery::release_cover::seed_test_cover;

const MONO_COVER: &str = "https://apiv2.monochrome.st/default/proxy/mi/282168064454320128-1A01.jpg";
const NETEASE_COVER: &str =
    "https://p2.music.126.net/L4ofD2OdVjxxh0jhbLysVw==/109951172762879055.jpg";
const MONO_ID: &str = "mc-a-282168064454320128";
const NETEASE_ID: &str = "ne-a-362597648";
const MONO_ARTIST: &str = "mc-b-153555933190950912";
const NETEASE_ARTIST: &str = "ne-b-37231059";

fn monochrome() -> Value {
    let artist = json!({"artistId":"153555933190950912","name":"Ado","displayName":"Ado"});
    json!({"releaseId":"282168064454320128","title":"Vivarium","artists":[artist],
    "releaseDate":"2026-02-17T00:00:00.000Z","releaseType":"SINGLE","trackCount":1,"discCount":1,
    "artwork":MONO_COVER,"upc":"199957388450","tracks":[
        {"trackId":"282168326804062208","title":"Vivarium","releaseId":"282168064454320128",
         "artists":[artist],"duration":243317,"discNumber":1,"trackNumber":1,"isrc":"JPPO02600259"}
    ]})
}

fn netease() -> Value {
    json!({"id":362597648,"name":"ビバリウム","artist":{"id":37231059,"name":"Ado"},
        "artists":[{"id":37231059,"name":"Ado"}],"type":"Single","size":1,
        "publishTime":1771344000000_i64,"picUrl":NETEASE_COVER})
}

fn artist(id: &str) -> DiscoveryArtist {
    DiscoveryArtist {
        id: id.into(),
        name: "Ado".into(),
        artwork: None,
        release_count: None,
    }
}

fn cover(invert: bool) -> image::RgbImage {
    image::RgbImage::from_fn(96, 96, |x, y| {
        let index = (x / 16 + y / 16) % 2 == u32::from(invert);
        image::Rgb(if index { [27, 62, 141] } else { [239, 148, 22] })
    })
}

async fn fixture() -> (
    tempfile::TempDir,
    Catalog,
    String,
    tokio::task::JoinHandle<()>,
) {
    fixture_with_tracks(false).await
}

async fn fixture_with_tracks(
    two: bool,
) -> (
    tempfile::TempDir,
    Catalog,
    String,
    tokio::task::JoinHandle<()>,
) {
    let folder = tempfile::tempdir().unwrap();
    let database = crate::open_database(&folder.path().join("vivarium.sqlite"))
        .await
        .unwrap();
    let root = {
        let mut tx = database.begin().await.unwrap();
        let root = crate::catalog::artist_identity::import(&mut tx, artist(MONO_ARTIST))
            .await
            .unwrap()
            .id;
        crate::catalog::artist_identity_groups::manual::confirm(
            &mut tx,
            &root,
            &[MONO_ARTIST.into()],
            artist(NETEASE_ARTIST),
            1,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        root
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let provider = Router::new()
        .route(
            "/artists/153555933190950912",
            get(|| async {
                Json(json!({
            "artistId":"153555933190950912","name":"Ado","albums":[monochrome()]}))
            }),
        )
        .route(
            "/releases/282168064454320128",
            get(move || async move {
                let mut album = monochrome();
                if two {
                    album["releaseType"] = "ALBUM".into();
                    album["trackCount"] = 2.into();
                    let mut second = album["tracks"][0].clone();
                    second["trackId"] = "282168326804062209".into();
                    second["title"] = "Second Movement".into();
                    second["duration"] = 180000.into();
                    second["trackNumber"] = 2.into();
                    second["isrc"] = "JPPO02600260".into();
                    album["tracks"].as_array_mut().unwrap().push(second);
                }
                Json(album)
            }),
        )
        .route(
            "/api/artist/37231059",
            get(|| async {
                Json(json!({
            "code":200,"artist":{"id":37231059,"name":"Ado"},"hotSongs":[]}))
            }),
        )
        .route(
            "/api/search/get",
            get(|| async { Json(json!({"code":200,"result":{"albums":[netease()]}})) }),
        )
        .route(
            "/api/v1/album/362597648",
            get(move || async move {
                let mut album = netease();
                if two {
                    album["name"] = "Vivarium".into();
                    album["type"] = "Album".into();
                    album["size"] = 2.into();
                }
                let mut songs = vec![json!({"id":362597649_i64,"name":album["name"],
                    "dt":243317,"ar":[{"id":37231059,"name":"Ado"}],"al":album})];
                if two {
                    songs.push(json!({"id":362597650_i64,"name":"Second Movement",
                        "dt":180000,"ar":[{"id":37231059,"name":"Ado"}],"al":album}));
                }
                Json(json!({"code":200,"album":album,"songs":songs}))
            }),
        );
    let task = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let catalog = Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        discovery: None,
        monochrome: Some(crate::metadata::monochrome::Monochrome::for_local_test(
            database.clone(),
            address,
        )),
        netease: Some(std::sync::Arc::new(
            crate::metadata::netease::Netease::for_local_test(database.clone(), address),
        )),
        bandcamp: None,
        khinsider: None,
        database,
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        metadata: None,
        artwork: None,
        local_identity: Default::default(),
    };
    (folder, catalog, root, task)
}

#[tokio::test]
async fn manual_artist_group_replays_the_vivarium_date_offset_but_not_conflicting_cover() {
    let (_folder, catalog, root, task) = fixture().await;
    seed_test_cover(MONO_COVER, &cover(false));
    seed_test_cover(NETEASE_COVER, &cover(true));
    let first = super::super::super::page(&catalog, NETEASE_ARTIST)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.albums.len(), 2);
    assert!(first.release_card_aliases.is_empty());
    seed_test_cover(NETEASE_COVER, &cover(false));
    let matched = super::super::super::page(&catalog, NETEASE_ARTIST)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(matched.albums.len(), 1);
    assert_eq!(matched.albums[0].title, "Vivarium");
    assert_eq!(matched.albums[0].id, MONO_ID);
    assert_eq!(matched.albums[0].artwork.as_deref(), Some(MONO_COVER));
    assert_eq!(
        matched
            .release_card_aliases
            .get(NETEASE_ID)
            .map(String::as_str),
        Some(MONO_ID)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM artist_release_decisions WHERE provenance='verified'"
        )
        .fetch_one(&catalog.database)
        .await
        .unwrap(),
        1
    );
    task.abort();
    let _ = task.await;
    let reopened = super::super::super::page(&catalog, &root)
        .await
        .unwrap()
        .unwrap();
    // A successful proof was saved; a temporary provider outage does not
    // split known cards when exact artist snapshots remain available.
    assert_eq!(reopened.albums.len(), 1);
    assert_eq!(reopened.release_card_aliases[NETEASE_ID], MONO_ID);
}

type Reply = (axum::http::StatusCode, Value);

async fn request(
    app: &Router,
    endpoint: &str,
    token: Option<&str>,
    payload: Value,
    id: Option<Uuid>,
) -> Reply {
    use axum::{
        body::{to_bytes, Body},
        http::{header, Request},
    };
    use tower::ServiceExt;
    let mut req = Request::post(endpoint)
        .extension(axum::extract::ConnectInfo(
            "127.0.0.1:1234".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(id) = id {
        req = req.header("Idempotency-Key", id.to_string());
    }
    let response = app
        .clone()
        .oneshot(req.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn exact_admin_release_preview_choice_restart_and_undo_leave_original_routes() {
    use axum::http::StatusCode as Status;
    let (folder, catalog, root, task) = fixture().await;
    let db = catalog.database.clone();
    let password = "test passphrase for local administrators only";
    crate::auth::bootstrap_admin(&db, "Owner", password)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO users SELECT ?, 'Listener', 'listener',password_hash,'user',
        'active',1,created_at,updated_at FROM users WHERE role='admin'",
    )
    .bind(Uuid::new_v4().to_string())
    .execute(&db)
    .await
    .unwrap();
    let auth = crate::auth::auth_router(db.clone(), &folder.path().join("key"))
        .await
        .unwrap();
    let login = |username| {
        request(
            &auth,
            "/v1/auth/login",
            None,
            json!({
                "username":username,"password":password,
                "device":{"id":Uuid::new_v4(),"name":"Release decision fixture","platform":"windows"}
            }),
            None,
        )
    };
    let (_, admin) = login("Owner").await;
    let (_, user) = login("Listener").await;
    let admin = admin["access_token"].as_str().unwrap();
    let user = user["access_token"].as_str().unwrap();
    let catalog = std::sync::Arc::new(catalog);
    let app = crate::catalog::metadata_api::recording_routes().with_state(catalog.clone());
    let path = format!("/v1/admin/artist-release-equivalences/{root}");
    let preview = format!("{path}/preview");
    let candidate = json!({"release_ids":[NETEASE_ID,MONO_ID]});
    assert_eq!(
        request(&app, &preview, Some(user), candidate.clone(), None)
            .await
            .0,
        Status::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            &preview,
            Some(admin),
            json!({"release_ids":[NETEASE_ID,"ne-a-2"]}),
            None
        )
        .await
        .0,
        Status::BAD_REQUEST
    );
    let (status, checked) = request(&app, &preview, Some(admin), candidate.clone(), None).await;
    assert_eq!(status, Status::OK, "{checked}");
    assert_eq!(checked["options"][0]["title"], "Vivarium");
    assert_eq!(checked["options"][1]["title"], "ビバリウム");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM artist_release_decisions")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    let mut confirm = json!({
        "release_ids":candidate["release_ids"],
        "retained_title_release_id":NETEASE_ID,
        "expected_revision":checked["revision"],
        "preview_fingerprint":checked["preview_fingerprint"],
    });
    let proof = confirm["preview_fingerprint"].clone();
    confirm["preview_fingerprint"] = "0".repeat(64).into();
    assert_eq!(
        request(
            &app,
            &path,
            Some(admin),
            confirm.clone(),
            Some(Uuid::new_v4())
        )
        .await
        .0,
        Status::CONFLICT
    );
    confirm["preview_fingerprint"] = proof;
    let key = Uuid::new_v4();
    let (status, result) = request(&app, &path, Some(admin), confirm.clone(), Some(key)).await;
    assert_eq!(status, Status::OK, "{result}");
    assert_eq!(
        request(&app, &path, Some(admin), confirm.clone(), Some(key))
            .await
            .0,
        Status::OK
    );
    assert_eq!(
        request(&app, &path, Some(admin), confirm, Some(Uuid::new_v4()))
            .await
            .0,
        Status::CONFLICT
    );
    let saved = super::super::super::page(&catalog, &root)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.albums[0].title, "ビバリウム");
    assert_eq!(saved.albums[0].id, MONO_ID);
    assert_eq!(saved.release_card_aliases[NETEASE_ID], MONO_ID);
    assert_eq!(saved.manual_release_merge_ids[NETEASE_ID], NETEASE_ID);
    assert_eq!(saved.manual_release_merges.len(), 1);
    {
        let mut db = db.acquire().await.unwrap();
        let row: (String,String,String,i64) = sqlx::query_as(
            "SELECT first_release_id,second_release_id,retained_title_release_id,active FROM artist_release_decisions"
        ).fetch_one(&mut *db).await.unwrap();
        assert_eq!(
            row,
            (MONO_ID.into(), NETEASE_ID.into(), NETEASE_ID.into(), 1)
        );
    }
    let revoke_path = format!("{path}/revoke");
    let revoke =
        json!({"release_ids":candidate["release_ids"],"expected_revision":result["revision"]});
    let revoke_key = Uuid::new_v4();
    let (status, response) = request(
        &app,
        &revoke_path,
        Some(admin),
        revoke.clone(),
        Some(revoke_key),
    )
    .await;
    assert_eq!(status, Status::OK, "{response}");
    assert_eq!(
        request(&app, &revoke_path, Some(admin), revoke, Some(revoke_key))
            .await
            .0,
        Status::OK
    );
    task.abort();
    let _ = task.await;
    let reopened = super::super::super::page(&catalog, &root)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened.albums.len(), 2);
    assert!(reopened.release_card_aliases.is_empty());
    assert!(reopened.manual_release_merges.is_empty());
}

mod global;

mod deezer_duration;
