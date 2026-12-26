use super::*;
use axum::{routing::get, Json, Router};
use serde_json::json;

fn album() -> Value {
    json!({
        "releaseId":"55", "releaseType":"ALBUM", "title":"Fixture Album",
        "releaseDate":"2024-03-02T00:00:00.000Z",
        "artwork":"https://apiv2.monochrome.st/default/proxy/mi/55-1A01.jpg",
        "artists":[{"artistId":"10","name":"Artist","avatar":"https://apiv2.monochrome.st/default/proxy/c/media/10-1A01.jpg"}],
        "tracks":[
            {"trackId":"89","releaseId":"55","title":"Later", "duration":150000, "discNumber":2,"trackNumber":1,"artists":[{"artistId":"10","name":"Artist"}]},
            {"trackId":"42","releaseId":"55","title":"Intro", "duration":125000, "discNumber":1,"trackNumber":1,"isrc":"ZZABC2400001","artists":[{"artistId":"10","name":"Artist"},{"artistId":"22","name":"Guest"}]}
        ]
    })
}

#[tokio::test]
async fn verified_catalog_preserves_ids_order_credits_and_separate_artwork_rules() {
    let temp = tempfile::tempdir().unwrap();
    let db = crate::open_database(&temp.path().join("monochrome.sqlite"))
        .await
        .unwrap();
    let app = Router::new()
        .route(
            "/search/tracks",
            get(|| async {
                Json(json!({"tracks":[{
                    "id":"42","trackId":"42","releaseId":"55","title":"Intro","duration":125000,
                    "artistIds":["10","22"],"artistNames":["Artist","Guest"],"isrc":"ZZABC2400001"
                }]}))
            }),
        )
        .route("/releases/55", get(|| async { Json(album()) }))
        .route(
            "/artists/10",
            get(|| async { Json(json!({"artistId":"10","name":"Artist","releases":[album()]})) }),
        );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", socket.local_addr().unwrap())).unwrap();
    let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    let provider = Monochrome::build(db.clone(), base, false).unwrap();
    let query = DiscoveryQuery {
        q: Some("Intro / & 雪".into()),
        id: None,
        offset: 0,
        scope: Scope::Recording,
    };
    let hits = provider.discover(&query).await.unwrap();
    let track = &hits.tracks[0];
    assert_eq!(track.id, "mc-t-42");
    assert_eq!(track.artist.id, "mc-b-10");
    assert_eq!(track.contributors.as_ref().unwrap()[0].id, "mc-b-22");
    assert_eq!(track.duration_ms, 125_000);
    assert_eq!(
        track.album.as_ref().unwrap().release_date.as_deref(),
        Some("2024-03-02")
    );
    let exact = DiscoveryQuery {
        q: None,
        id: Some(track.id.clone()),
        ..query.clone()
    };
    assert_eq!(provider.discover(&exact).await.unwrap().tracks.len(), 1);
    let release = DiscoveryQuery {
        scope: Scope::Release,
        id: Some("mc-a-55".into()),
        ..exact.clone()
    };
    let tracks = provider.discover(&release).await.unwrap().tracks;
    assert_eq!(
        tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["mc-t-42", "mc-t-89"]
    );
    let isrc: String =
        sqlx::query_scalar("SELECT isrc FROM monochrome_track_releases WHERE track_id='42'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(isrc, "ZZABC2400001");

    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(r#"[{"operation":"artwork","source":"monochrome","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    let hidden = provider.discover(&release).await.unwrap();
    assert!(hidden.albums[0].artwork.is_none());
    assert!(hidden.tracks[0].artist.artwork.is_none());
    assert!(provider.cover(55).await.is_none());

    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(r#"[{"operation":"metadata","source":"monochrome","enabled":false,"priority":0}]"#)
        .execute(&db)
        .await
        .unwrap();
    assert!(provider.discover(&release).await.is_err());
    assert!(provider.cover(55).await.is_some());
    task.abort();
}

#[tokio::test]
async fn artist_page_scopes_joint_release_to_exact_credited_artist_without_changing_global_credits()
{
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("joint.sqlite"))
        .await
        .unwrap();
    let mut joint = album();
    joint["artists"] =
        json!([{"artistId":"10","name":"Composer"},{"artistId":"22","name":"Studio"}]);
    let fixture = std::sync::Arc::new(move |path: &str| match path {
        "/artists/22" => Ok(
            json!({"artistId":"22","name":"Studio","albums":[joint.clone(),{
                "releaseId":"56","title":"Unrelated","releaseType":"ALBUM","releaseDate":"2024-03-02",
                "artists":[{"artistId":"33","name":"Studio"}]
            }]}),
        ),
        "/releases/55" => Ok(joint.clone()),
        _ => Err(MetadataError::Unavailable),
    });
    let provider = Monochrome::for_json_fixture(db, fixture);
    let page = provider
        .discover(&DiscoveryQuery {
            q: None,
            id: Some("mc-b-22".into()),
            offset: 0,
            scope: Scope::Artist,
        })
        .await
        .unwrap();
    assert_eq!(page.albums[0].artist.as_ref().unwrap().id, "mc-b-22");
    assert_eq!(page.albums[1].artist.as_ref().unwrap().id, "mc-b-33");
    let exact = provider
        .discover(&DiscoveryQuery {
            q: None,
            id: Some("mc-a-55".into()),
            offset: 0,
            scope: Scope::Release,
        })
        .await
        .unwrap();
    assert_eq!(exact.albums[0].artist.as_ref().unwrap().id, "mc-b-10");
    assert!(provider
        .artist_release_evidence("mc-a-55", &page.artists[0], true, false, 100)
        .await
        .unwrap()
        .is_some());
    assert!(provider
        .artist_release_evidence("mc-a-55", &page.artists[0], false, false, 100)
        .await
        .unwrap()
        .is_none());
}

#[test]
fn route_builder_cannot_address_audio_or_change_the_origin() {
    let origin = Url::parse("https://apiv2.monochrome.st/default/").unwrap();
    let url = Route::Tracks("cats&secret=../track/42")
        .url(&origin)
        .unwrap();
    assert_eq!(url.path(), "/default/search/tracks");
    let parameters: Vec<_> = url.query_pairs().collect();
    assert_eq!(parameters.len(), 2);
    assert_eq!(parameters[0].1, "cats&secret=../track/42");
    assert_eq!(url.host_str(), Some(HOST));
    assert!(projection::id(&json!({"id":"41","trackId":"42"}), "trackId").is_none());
}

#[tokio::test]
#[ignore = "opt-in live public Monochrome metadata; never requests audio"]
async fn live_public_catalog_and_exact_release() {
    let temp = tempfile::tempdir().unwrap();
    let db = crate::open_database(&temp.path().join("mono-live.sqlite"))
        .await
        .unwrap();
    let provider = Monochrome::new(db).unwrap();
    let query = DiscoveryQuery {
        q: Some("Arijit Singh".into()),
        id: None,
        offset: 0,
        scope: Scope::All,
    };
    let hits = provider.discover(&query).await.unwrap();
    let hit = hits.albums.first().expect("at least one public release");
    assert!(hits
        .artists
        .iter()
        .any(|artist| artist.name == "Arijit Singh"));
    let exact = provider
        .discover(&DiscoveryQuery {
            q: None,
            id: Some(hit.id.clone()),
            offset: 0,
            scope: Scope::Release,
        })
        .await
        .unwrap();
    assert_eq!(exact.albums[0].id, hit.id);
    assert!(!exact.tracks.is_empty());
    assert!(exact.albums[0]
        .artwork
        .as_deref()
        .and_then(meowwave_native_music::monochrome_artwork::cover_url)
        .is_some());
}
