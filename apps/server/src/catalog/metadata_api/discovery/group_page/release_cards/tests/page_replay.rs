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

#[tokio::test]
async fn manual_artist_group_replays_the_vivarium_date_offset_but_not_conflicting_cover() {
    let folder = tempfile::tempdir().unwrap();
    let database = crate::open_database(&folder.path().join("vivarium.sqlite"))
        .await
        .unwrap();
    {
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
    }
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
            get(|| async { Json(monochrome()) }),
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
            get(|| async {
                Json(json!({
            "code":200,"album":netease(),"songs":[{"id":362597649_i64,"name":"ビバリウム",
                "dt":243317,"ar":[{"id":37231059,"name":"Ado"}],"al":netease()}]}))
            }),
        );
    let task = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let catalog = Catalog {
        artist_evidence_flight: Default::default(),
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
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM artist_identity_release_equivalences")
            .fetch_one(&catalog.database)
            .await
            .unwrap(),
        0
    );
    task.abort();
}
