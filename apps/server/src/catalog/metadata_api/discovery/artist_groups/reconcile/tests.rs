use super::*;

fn node(id: &str) -> Node {
    Node {
        root: None,
        profiles: vec![DiscoveryArtist {
            id: id.to_owned(),
            name: "Becko".into(),
            artwork: None,
            release_count: None,
        }],
        sources: BTreeSet::from([groups::artist_source(id).unwrap()]),
        listed: true,
    }
}

fn graph(pairs: &[(usize, usize)]) -> Graph {
    pairs
        .iter()
        .copied()
        .map(|pair| (pair, Vec::new()))
        .collect()
}

#[test]
fn independently_confirmed_providers_share_one_component_without_name_only_links() {
    let nodes = [
        node("10"),
        node("mc-b-20"),
        node("bc-b-30"),
        node("ne-b-40"),
        node("mc-b-21"),
    ];
    let direct = graph(&[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    assert_eq!(
        confirmed_components(&nodes, &direct, &HashSet::new()),
        [vec![0, 1, 2, 3]]
    );
    let alternative = graph(&[(0, 1), (0, 2), (1, 2), (0, 4)]);
    assert!(confirmed_components(&nodes, &alternative, &HashSet::new()).is_empty());
    let chain = graph(&[(0, 1), (1, 2)]);
    assert!(confirmed_components(&nodes, &chain, &HashSet::new()).is_empty());
    let other_pair = [node("bc-b-30"), node("ne-b-40")];
    assert_eq!(
        confirmed_components(&other_pair, &graph(&[(0, 1)]), &HashSet::new()),
        [vec![0, 1]]
    );
}

#[test]
fn an_unproven_extra_provider_does_not_hide_a_verified_core() {
    let nodes = [
        node("10"),
        node("mc-b-20"),
        node("bc-b-30"),
        node("ne-b-40"),
        node("mc-b-21"),
    ];
    let core = graph(&[(0, 1), (0, 2), (1, 2), (0, 3)]);
    assert_eq!(
        confirmed_components(&nodes, &core, &HashSet::from([(1, 3), (2, 3)])),
        [vec![0, 1, 2]]
    );
    assert!(confirmed_components(&nodes, &core, &HashSet::from([(0, 4), (2, 4)])).is_empty());
}

#[test]
fn misfiled_singles_do_not_block_the_stronger_already_linked_artist_group() {
    let mut group = node("mc-b-20");
    let netease = node("ne-b-30");
    group.profiles.extend(netease.profiles);
    group.sources.extend(netease.sources);
    let nodes = [node("10"), group, node("ne-b-31")];
    let proof = |support| proof::Proof {
        method: artist_evidence::Evidence::MultipleReleases,
        support,
        editions: Vec::new(),
    };
    let mut graph = Graph::from([
        (
            (0, 1),
            vec![
                (
                    "10".into(),
                    "mc-b-20".into(),
                    proof(proof::Support::FullAlbum),
                ),
                (
                    "10".into(),
                    "ne-b-30".into(),
                    proof(proof::Support::FullAlbum),
                ),
            ],
        ),
        (
            (0, 2),
            vec![(
                "10".into(),
                "ne-b-31".into(),
                proof(proof::Support::ShortReleases),
            )],
        ),
    ]);
    assert_eq!(
        confirmed_components(&nodes, &graph, &HashSet::new()),
        [vec![0, 1]]
    );
    graph.get_mut(&(0, 2)).unwrap()[0].2.support = proof::Support::FullAlbum;
    assert!(confirmed_components(&nodes, &graph, &HashSet::new()).is_empty());
}

#[test]
fn common_names_check_saved_links_first_without_dropping_other_candidates() {
    let mut nodes = [
        node("10"),
        node("11"),
        node("12"),
        node("13"),
        node("ne-b-20"),
        node("ne-b-21"),
        node("ne-b-22"),
        node("mc-b-30"),
    ];
    nodes[7].root = Some("saved-catalog-artist".into());
    nodes[7].listed = false;
    let enabled = [SourceId::Deezer, SourceId::Netease, SourceId::Monochrome];
    let plan = planned_pairs(&nodes, &enabled).unwrap();
    assert_eq!(plan.len(), 19);
    assert!(plan[..7].iter().all(|&(_, right)| right == 7));
    let one_verified = graph(&[(0, 7)]);
    assert_eq!(
        confirmed_components(&nodes, &one_verified, &HashSet::new()),
        [vec![0, 7]]
    );
    assert!(confirmed_components(&nodes, &one_verified, &HashSet::from([(1, 7)])).is_empty());
}

#[test]
fn independent_albums_keep_a_verified_pair_when_a_third_provider_is_incomplete() {
    let mut nodes = [node("10"), node("mc-b-20"), node("ne-b-30")];
    let proof = |support| proof::Proof {
        method: artist_evidence::Evidence::MultipleReleases,
        support,
        editions: Vec::new(),
    };
    let mut graph = Graph::from([
        (
            (0, 1),
            vec![(
                "10".into(),
                "mc-b-20".into(),
                proof(proof::Support::IndependentFullAlbums),
            )],
        ),
        (
            (0, 2),
            vec![(
                "10".into(),
                "ne-b-30".into(),
                proof(proof::Support::FullAlbum),
            )],
        ),
    ]);
    assert_eq!(
        confirmed_components(&nodes, &graph, &HashSet::from([(1, 2)])),
        [vec![0, 1]]
    );

    // There is no tie-break between two competing profiles in one provider.
    nodes[2] = node("mc-b-21");
    assert!(confirmed_components(&nodes, &graph, &HashSet::new()).is_empty());
    nodes[2] = node("ne-b-30");

    graph.get_mut(&(0, 2)).unwrap()[0].2.support = proof::Support::IndependentFullAlbums;
    assert!(confirmed_components(&nodes, &graph, &HashSet::new()).is_empty());

    // Once the third direct comparison is verified, use all three providers.
    graph.insert(
        (1, 2),
        vec![(
            "mc-b-20".into(),
            "ne-b-30".into(),
            proof(proof::Support::ShortReleases),
        )],
    );
    assert_eq!(
        confirmed_components(&nodes, &graph, &HashSet::new()),
        [vec![0, 1, 2]]
    );
}

#[test]
fn unchecked_same_source_rival_cannot_hide_an_independently_verified_subset() {
    let nodes = [
        node("10"),
        node("mc-b-20"),
        node("ne-b-30"),
        node("ne-b-31"),
        node("ne-b-32"),
        node("ne-b-33"),
    ];
    let proof = |support| proof::Proof {
        method: artist_evidence::Evidence::MultipleReleases,
        support,
        editions: Vec::new(),
    };
    let mut graph = Graph::from([
        (
            (0, 1),
            vec![(
                "10".into(),
                "mc-b-20".into(),
                proof(proof::Support::IndependentFullAlbums),
            )],
        ),
        (
            (0, 2),
            vec![(
                "10".into(),
                "ne-b-30".into(),
                proof(proof::Support::FullAlbum),
            )],
        ),
        (
            (1, 2),
            vec![(
                "mc-b-20".into(),
                "ne-b-30".into(),
                proof(proof::Support::FullAlbum),
            )],
        ),
    ]);
    let unavailable = HashSet::from([(0, 3), (1, 3)]);
    let multiple_unavailable = HashSet::from([(0, 3), (1, 3), (0, 4), (1, 4)]);
    assert_eq!(
        confirmed_components(&nodes, &graph, &unavailable),
        [vec![0, 1]],
        "an ambiguous NetEase slot does not invalidate the directly verified Deezer/Monochrome core",
    );
    assert_eq!(
        confirmed_components(&nodes, &graph, &HashSet::new()),
        [vec![0, 1, 2]],
        "resolved namesakes do not prevent all three proven profiles joining",
    );
    assert_eq!(
        confirmed_components(&nodes, &graph, &multiple_unavailable),
        [vec![0, 1]],
        "a group of four same-name profiles keeps all unresolved slots out",
    );
    graph.get_mut(&(0, 1)).unwrap()[0].2.support = proof::Support::FullAlbum;
    assert!(confirmed_components(&nodes, &graph, &unavailable).is_empty());
}

#[tokio::test]
async fn primary_model_groups_the_available_artist_profiles_without_an_unavailable_namesake() {
    let _gate = crate::ai::TEST_MODEL_GATE.lock().await;
    use axum::{routing::post, Json, Router};
    use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
    use serde_json::{json, Value};
    let folder = tempfile::tempdir().unwrap();
    let database = crate::open_database(&folder.path().join("primary.sqlite"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let input: Value =
                serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
            assert_eq!(input["nodes"].as_array().unwrap().len(), 4);
            assert_eq!(input["nodes"][3]["eligible"], false);
            let options = input["options"].as_array().unwrap();
            let choice = options
                .iter()
                .find(|option| option["nodes"] == json!([0, 1, 2]))
                .unwrap();
            assert!(options
                .iter()
                .all(|option| !option["nodes"].as_array().unwrap().contains(&json!(3))));
            let answer = json!({"matches":[choice["index"].clone()],"abstain":false});
            Json(json!({"choices":[{"message":{"content":answer.to_string()}}]}))
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    sqlx::query("UPDATE ai_settings SET enabled=1,model='fixture',base_url=? WHERE id=1")
        .bind(url)
        .execute(&database)
        .await
        .unwrap();
    let catalog = Catalog {
        database: database.clone(),
        artist_evidence_flight: Default::default(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        discovery: None,
        monochrome: None,
        netease: None,
        bandcamp: None,
        khinsider: None,
        metadata: None,
        artwork: None,
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        local_identity: Default::default(),
    };
    let artists: Vec<_> = ["10", "mc-b-20", "ne-b-30", "ne-b-31"]
        .into_iter()
        .map(|id| node(id).profiles.remove(0))
        .collect();
    let albums = artists[..3]
        .iter()
        .enumerate()
        .flat_map(|(i, artist)| {
            ["The first release", "The second release"]
                .into_iter()
                .enumerate()
                .map(move |(j, title)| {
                    let id = match i {
                        0 => format!("{}", 100 + j),
                        1 => format!("mc-a-{}", 200 + j),
                        _ => format!("ne-a-{}", 300 + j),
                    };
                    DiscoveryAlbum {
                        import_track_count: None,
                        id,
                        title: title.into(),
                        artist: Some(artist.clone()),
                        artwork: None,
                        release_date: Some("2024-02-10".into()),
                        release_type: Some("album".into()),
                    }
                })
        })
        .collect();
    let result = DiscoveryResult {
        artists: artists.clone(),
        albums,
        ..Default::default()
    };
    let cohort = Cohort {
        key: "becko".into(),
        profiles: artists.iter().collect(),
    };
    let listed = artists.iter().map(|a| a.id.as_str()).collect();
    compare_cohort(
        &catalog,
        cohort,
        &listed,
        &[SourceId::Deezer, SourceId::Monochrome, SourceId::Netease],
        Instant::now() + Duration::from_secs(15),
        &Aliases::new(),
        &result,
    )
    .await
    .unwrap();
    let mut db = database.acquire().await.unwrap();
    let resolved = groups::resolve_keys(&mut db, &["10", "mc-b-20", "ne-b-30", "ne-b-31"])
        .await
        .unwrap();
    assert_eq!(resolved.get("10"), resolved.get("mc-b-20"));
    assert_eq!(resolved.get("10"), resolved.get("ne-b-30"));
    assert!(resolved.contains_key("10"));
    assert_ne!(resolved.get("10"), resolved.get("ne-b-31"));
    task.abort();
}
