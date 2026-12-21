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
