use super::*;
use crate::metadata::deezer::DiscoveryArtist;

fn release(
    id: &str,
    artist_id: &str,
    title: &str,
    kind: &str,
    day: &str,
) -> (DiscoveryAlbum, String) {
    (
        DiscoveryAlbum {
            import_track_count: None,
            id: id.into(),
            title: title.into(),
            artist: Some(DiscoveryArtist {
                id: artist_id.into(),
                name: "Fixture artist".into(),
                artwork: None,
                release_count: None,
            }),
            artwork: None,
            release_date: Some(day.into()),
            release_type: Some(kind.into()),
        },
        artist_id.into(),
    )
}

#[test]
fn same_single_from_three_artist_profiles_renders_one_card_without_proof_rows() {
    let rows = vec![
        release("1", "10", "Pvp", "single", "2011-10-22"),
        release("mc-a-1", "mc-b-11", "Pvp - Single", "single", "2011-10-22"),
        release("ne-a-1", "ne-b-12", "PVP", "single", "2011-10-22"),
    ];
    let mut rows = rows;
    rows[1].0.artwork = Some("https://fixture.test/cover.png".into());
    let (result, aliases) = cards(rows, &BTreeMap::new());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].id, "1");
    assert!(result[0].artwork.is_some());
    assert_eq!(aliases.get("mc-a-1").map(String::as_str), Some("1"));
    assert_eq!(aliases.get("ne-a-1").map(String::as_str), Some("1"));
}

#[test]
fn distinct_versions_and_ambiguous_same_source_rows_stay_visible() {
    let original = release("1", "10", "A release", "album", "2020-02-03");
    let mut guest = release("mc-a-4", "mc-b-11", "A release", "album", "2020-02-03");
    guest.0.artist.as_mut().unwrap().id = "mc-b-20".into();
    let rows = vec![
        original.clone(),
        release(
            "mc-a-1",
            "mc-b-11",
            "A release (Deluxe)",
            "album",
            "2020-02-03",
        ),
        release("mc-a-2", "mc-b-11", "A release", "album", "2020-02-04"),
        release("mc-a-3", "mc-b-11", "A release", "album", "2020"),
        guest,
        release("ne-a-3", "ne-b-12", "A release", "ep", "2020-02-03"),
    ];
    assert_eq!(cards(rows, &BTreeMap::new()).0.len(), 6);
    let ambiguous = vec![
        original,
        release("2", "10", "A release", "album", "2020-02-03"),
        release("mc-a-1", "mc-b-11", "A release", "album", "2020-02-03"),
    ];
    assert_eq!(cards(ambiguous, &BTreeMap::new()).0.len(), 3);
}

#[test]
fn display_title_does_not_choose_another_route_or_replace_current_artwork() {
    let mut first = release("ne-a-1", "ne-b-12", "患者A", "single", "2026-10-24");
    first.0.artwork = Some("https://fixture.test/first.png".into());
    let mut next = release("mc-a-2", "mc-b-20", "Patient A", "single", "2026-10-23");
    next.0.artwork = Some("https://fixture.test/second.png".into());
    let identities = BTreeMap::from([
        ("ne-a-1".into(), "mc-a-2".into()),
        ("mc-a-2".into(), "mc-a-2".into()),
    ]);
    for (x, y) in [(first.clone(), next.clone()), (next, first)] {
        let (result, aliases) = cards(vec![x.clone(), y.clone()], &identities);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].title, "Patient A");
        assert_eq!(result[0].artwork, x.0.artwork);
        assert_eq!(result[0].id, x.0.id);
        assert_eq!(result[0].release_date, x.0.release_date);
        assert_eq!(aliases.get(&y.0.id), Some(&x.0.id));
        assert_eq!(cards(vec![x, y], &BTreeMap::new()).0.len(), 2);
    }
}

mod page_replay;

#[test]
fn joint_release_keeps_priority_provider_route_and_does_not_replace_it_with_other_duration() {
    let mono = release(
        "mc-a-55",
        "mc-b-22",
        "Genshin Impact - Jade Moon Upon a Sea of Clouds",
        "album",
        "2020-11-06",
    );
    let deezer = release(
        "56",
        "10",
        "Genshin Impact - Jade Moon Upon a Sea of Clouds",
        "album",
        "2020-11-06",
    );
    let (out, aliases) = cards(vec![mono.clone(), deezer.clone()], &BTreeMap::new());
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, "mc-a-55");
    assert_eq!(aliases.get("56").map(String::as_str), Some("mc-a-55"));
    let (out, aliases) = cards(vec![deezer, mono], &BTreeMap::new());
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, "56");
    assert_eq!(aliases.get("mc-a-55").map(String::as_str), Some("56"));
}

#[test]
fn display_title_prefers_non_han_then_metadata_source_priority() {
    let rows = vec![
        release(
            "mc-a-91",
            "mc-b-11",
            "原神-风的来信",
            "single",
            "2026-09-29",
        ),
        release("92", "10", "Letter From the Wind", "single", "2026-09-29"),
        release(
            "ne-a-93",
            "ne-b-12",
            "A Letter From the Wind",
            "single",
            "2026-09-29",
        ),
    ];
    let known = BTreeMap::from([
        ("mc-a-91".into(), "91".into()),
        ("92".into(), "91".into()),
        ("ne-a-93".into(), "91".into()),
    ]);
    let (cards, aliases) = cards(rows, &known);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id, "mc-a-91");
    assert_eq!(cards[0].title, "Letter From the Wind");
    assert_eq!(aliases["92"], "mc-a-91");
}

#[test]
fn confirmed_sparse_guest_card_inherits_missing_primary_classification() {
    let primary = release("1", "10", "Soundtrack", "album", "2024-04-24");
    let mut guest = release("ne-a-2", "ne-b-20", "Soundtrack", "album", "2024-04-24");
    guest.1 = "ne-b-12".into();
    guest.0.release_type = None;
    guest.0.release_date = None;
    let rows = vec![guest, primary];
    assert_eq!(cards(rows.clone(), &BTreeMap::new()).0.len(), 2);
    let editions = BTreeMap::from([("1".into(), "1".into()), ("ne-a-2".into(), "1".into())]);
    let (merged, aliases) = cards(rows, &editions);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].id, "ne-a-2");
    assert_eq!(merged[0].release_type.as_deref(), Some("album"));
    assert_eq!(merged[0].release_date.as_deref(), Some("2024-04-24"));
    assert_eq!(aliases["1"], "ne-a-2");
}
