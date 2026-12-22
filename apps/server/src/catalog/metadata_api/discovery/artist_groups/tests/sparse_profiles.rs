use super::*;

fn owner(id: &str) -> DiscoveryArtist {
    DiscoveryArtist {
        id: id.into(),
        name: "Fixture Artist".into(),
        artwork: None,
        release_count: None,
    }
}

fn release() -> Value {
    json!({"id":501,"title":"Fixture Solo","artist":deezer_artist(10,"Fixture Artist"),
        "record_type":"single","release_date":"2025-03-01","nb_tracks":1})
}

fn mono_track(title: &str, second: bool) -> Value {
    let credits = if second {
        vec![
            mono_artist(90, "Partner"),
            mono_artist(20, "Fixture Artist"),
        ]
    } else {
        vec![mono_artist(20, "Fixture Artist")]
    };
    json!({"trackId":if second {"302"} else {"301"},"duration":181000,
        "title":title,"artists":credits,"isrc":if second {"RUA1D2400002"} else {"RUA1D2400001"}})
}

#[tokio::test]
async fn two_distinct_codes_confirm_sparse_artist_using_a_guest_recording() {
    let dir = tempfile::tempdir().unwrap();
    let database = crate::open_database(&dir.path().join("artist-codes.sqlite"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route(
            "/artist/10/albums",
            get(|| async { Json(json!({"data":[release()]})) }),
        )
        .route(
            "/artists/20",
            get(|| async {
                Json(json!({"artistId":"20","name":"Fixture Artist",
                "topTracks":[mono_track("Fixture Guest",true)]}))
            }),
        )
        .route(
            "/search/tracks",
            get(|Query(query): Query<BTreeMap<String, String>>| async move {
                assert_eq!(query["q"], "Fixture Solo");
                Json(json!({"tracks":[mono_track("Fixture Solo",false)]}))
            }),
        )
        .route(
            "/track/{code}",
            get(|Path(code): Path<String>| async move {
                let second = code.ends_with('2');
                let performer = deezer_artist(10, "Fixture Artist");
                let main = if second {
                    deezer_artist(91, "Partner")
                } else {
                    performer.clone()
                };
                Json(
                    json!({"id":if second {602} else {601},"artist":main,"duration":181,
                "contributors":[main,performer],
                "title":if second {"Fixture Guest"} else {"Fixture Solo"},
                "isrc":code.trim_start_matches("isrc:")}),
                )
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let catalog = Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        discovery: Some(crate::metadata::deezer::Deezer::for_local_test(address)),
        monochrome: Some(crate::metadata::monochrome::Monochrome::for_local_test(
            database.clone(),
            address,
        )),
        database,
        bandcamp: None,
        netease: None,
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
    let primary = owner("10");
    let peer = owner("mc-b-20");
    let proof = proof::RequestCache::default()
        .compare(&catalog, &primary, &peer)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        proof.method,
        artist_evidence::Evidence::RecordingCredits {
            recordings: 2,
            isrc: true
        }
    );
    assert!(proof.editions.is_empty());
    server.abort();
}
