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
    assert_eq!(confirmed_components(&nodes, &direct), [vec![0, 1, 2, 3]]);
    let alternative = graph(&[(0, 1), (0, 2), (1, 2), (0, 4)]);
    assert!(confirmed_components(&nodes, &alternative).is_empty());
    let chain = graph(&[(0, 1), (1, 2)]);
    assert!(confirmed_components(&nodes, &chain).is_empty());
    let other_pair = [node("bc-b-30"), node("ne-b-40")];
    assert_eq!(
        confirmed_components(&other_pair, &graph(&[(0, 1)])),
        [vec![0, 1]]
    );
}
