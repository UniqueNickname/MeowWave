use super::*;

fn localized_artist() -> Value {
    json!({"id":30,"name":"あいっこ","alias":["Aikko"]})
}

fn localized_release(id: u64) -> Value {
    json!({"id":id,"name":track_title(id),"artist":localized_artist(),
        "publishTime":1_612_368_000_000_i64,"type":"Single","size":2})
}

fn localized_routes(router: Router) -> Router {
    router
        .route(
            "/api/search/get",
            get(|Query(q): Query<BTreeMap<String, String>>| async move {
                let result = match q["type"].as_str() {
                    "100" => json!({"artists":[localized_artist(),{"id":31,"name":"Aikko"}]}),
                    "10" if q["s"] == "あいっこ" => {
                        json!({"albums":[localized_release(301), localized_release(302)]})
                    }
                    "10" => json!({"albums":[]}),
                    _ => json!({"songs":[]}),
                };
                Json(json!({"code":200,"result":result}))
            }),
        )
        .route(
            "/api/artist/{id}",
            get(|Path(id): Path<u64>| async move {
                Json(json!({"code":200,"artist":{"id":id},"hotSongs":[]}))
            }),
        )
        .route(
            "/api/v1/album/{id}",
            get(|Path(id): Path<u64>| async move {
                let title = track_title(id);
                let album = localized_release(id);
                Json(json!({"code":200,"album":album,"songs":[
                    {"id":id*10,"name":title,"dt":180_000,"ar":[localized_artist()],"al":album},
                    {"id":id*10+1,"name":format!("{title} outro"),"dt":180_000,"ar":[localized_artist()],"al":album}
                ]}))
            }),
        )
}

#[tokio::test]
async fn localized_artist_extends_a_saved_group_without_absorbing_its_exact_namesake() {
    let temp = tempfile::tempdir().unwrap();
    let db = crate::open_database(&temp.path().join("aliases.sqlite"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = localized_routes(fixture_server(Arc::new(AtomicUsize::new(0))));
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let mut catalog = Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        discovery: Some(crate::metadata::deezer::Deezer::for_local_test(address)),
        monochrome: Some(crate::metadata::monochrome::Monochrome::for_local_test(
            db.clone(),
            address,
        )),
        database: db.clone(),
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
    let query = DiscoveryQuery {
        scope: Scope::Artist,
        id: None,
        q: Some("aikko".into()),
        offset: 0,
    };
    let before = super::super::super::resolve(&catalog, query.clone())
        .await
        .unwrap();
    let root = before.canonical_artists["10"].clone();
    catalog.netease = Some(Arc::new(crate::metadata::netease::Netease::for_local_test(
        db, address,
    )));
    for name in ["aikko", "あいっこ"] {
        let search = super::super::super::resolve(
            &catalog,
            DiscoveryQuery {
                q: Some(name.into()),
                ..query.clone()
            },
        )
        .await
        .unwrap();
        assert_eq!(search.canonical_artists.get("10"), Some(&root));
        assert_eq!(search.canonical_artists.get("mc-b-20"), Some(&root));
        assert_eq!(search.canonical_artists.get("ne-b-30"), Some(&root));
        assert!(search.artists.iter().any(|artist| artist.id == "ne-b-31"));
        assert!(!search.canonical_artists.contains_key("ne-b-31"));
        assert!(!serde_json::to_string(&search)
            .unwrap()
            .contains("artist_lookup_aliases"));
    }
    task.abort();
}
