use super::*;

fn english(index: usize) -> &'static str {
    ["Forest of the Wind", "Across the Silent Sea"][index]
}

fn localized(index: usize) -> String {
    format!("幻想-圣音之旅 {}", english(index))
}

fn song(index: usize, position: u32) -> String {
    format!("Fixture Motif {index} Part {position}")
}

fn release_mono(index: usize) -> Value {
    let release_id = (201 + index).to_string();
    let tracks = (1..=8)
        .map(|pos| {
            json!({
                "trackId":format!("9{index}{pos}"),"releaseId":release_id,"title":song(index,pos),
                "artists":[mono_artist(20,"Fixture Ensemble")],"duration":181_100+pos*1000,
                "discNumber":if pos <= 4 { 1 } else { 2 },"trackNumber":1
            })
        })
        .collect::<Vec<_>>();
    json!({"releaseId":release_id,"title":english(index),
        "artists":[mono_artist(20,"Fixture Ensemble")],"releaseDate":"2025-06-02T00:00:00.000Z",
        "releaseType":"ALBUM","trackCount":8,"discCount":2,"tracks":tracks})
}

fn release_deezer(index: usize) -> Value {
    let tracks = (1..=8)
        .map(|pos| {
            json!({
                "id":1000+index as u32*20+pos,"title":song(index,pos),
                "artist":deezer_artist(10,"Fixture Ensemble"),"duration":181+pos
            })
        })
        .collect::<Vec<_>>();
    json!({"id":101+index,"title":english(index),"artist":deezer_artist(10,"Fixture Ensemble"),
        "release_date":"2025-06-02","record_type":"album","nb_tracks":8,"tracks":{"data":tracks}})
}

fn release_netease(index: usize) -> Value {
    json!({"id":401+index,"name":localized(index),"artist":{"id":30,"name":"Fixture Ensemble"},
        "artists":[{"id":30,"name":"Fixture Ensemble"}],"type":"Album","size":8,
        "publishTime":1748793600000_i64})
}

#[tokio::test]
async fn bilingual_releases_confirm_one_stable_profile_across_three_enabled_sources() {
    let dir = tempfile::tempdir().unwrap();
    let database = crate::open_database(&dir.path().join("three-sources.sqlite"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let api = Router::new()
        .route("/search/artist", get(|| async {
            Json(json!({"data":[deezer_artist(10,"Fixture Ensemble")]}))
        }))
        .route("/search/artists", get(|| async {
            Json(json!({"artists":[mono_artist(20,"Fixture Ensemble")]}))
        }))
        .route("/artist/10/albums", get(|| async {
            Json(json!({"data":[release_deezer(0),release_deezer(1)]}))
        }))
        .route("/album/{id}", get(|Path(id): Path<usize>| async move { Json(release_deezer(id-101)) }))
        .route("/artists/20", get(|| async {
            Json(json!({"artistId":"20","name":"Fixture Ensemble","albums":[release_mono(0),release_mono(1)]}))
        }))
        .route("/api/artist/30", get(|| async {
            Json(json!({"code":200,"artist":{"id":30,"name":"Fixture Ensemble"},"hotSongs":[]}))
        }))
        .route("/api/search/get", get(|Query(params): Query<BTreeMap<String,String>>| async move {
            if params["type"] == "100" {
                Json(json!({"code":200,"result":{"artists":[{"id":30,"name":"Fixture Ensemble"}]}}))
            } else {
                Json(json!({"code":200,"result":{"albums":[release_netease(0), release_netease(1)]}}))
            }
        }))
        .route("/api/v1/album/{id}", get(|Path(id): Path<usize>| async move {
            let index = id-401;
            let album = release_netease(index);
            let songs = (1..=8).map(|pos| json!({
                "id":2000+index as u32*20+pos,"name":format!("器乐作品 {}",song(index,pos)),
                "ar":[{"id":30,"name":"Fixture Ensemble"}],"dt":181_500+pos*1000,
                "al":album,
            })).collect::<Vec<_>>();
            Json(json!({"code":200,"album":album,"songs":songs}))
        }));
    let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
    let catalog = Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        discovery: Some(crate::metadata::deezer::Deezer::for_local_test(address)),
        monochrome: Some(crate::metadata::monochrome::Monochrome::for_local_test(
            database.clone(),
            address,
        )),
        netease: Some(Arc::new(crate::metadata::netease::Netease::for_local_test(
            database.clone(),
            address,
        ))),
        database,
        bandcamp: None,
        khinsider: None,
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        metadata: None,
        artwork: None,
        local_identity: Default::default(),
    };
    let query = DiscoveryQuery {
        q: Some("Fixture Ensemble".into()),
        scope: Scope::Artist,
        id: None,
        offset: 0,
    };
    let first = super::super::super::resolve(&catalog, query.clone())
        .await
        .unwrap();
    let key = first
        .canonical_artists
        .get("10")
        .expect("confirmed three-source identity");
    assert_eq!(first.canonical_artists.get("mc-b-20"), Some(key));
    assert_eq!(first.canonical_artists.get("ne-b-30"), Some(key));
    let again = super::super::super::resolve(&catalog, query).await.unwrap();
    assert_eq!(again.canonical_artists.get("ne-b-30"), Some(key));
    server.abort();
}
