use super::*;
use crate::metadata::deezer::DiscoveryArtist;
fn row(id: &str, owner: &str, title: &str, day: &str) -> (DiscoveryAlbum, String) {
    (
        DiscoveryAlbum {
            import_track_count: None,
            id: id.into(),
            title: title.into(),
            artist: Some(DiscoveryArtist {
                id: owner.into(),
                name: "Artist".into(),
                artwork: None,
                release_count: None,
            }),
            artwork: None,
            release_date: Some(day.into()),
            release_type: Some("single".into()),
        },
        owner.into(),
    )
}
#[test]
fn import_reviews_three_berserk_singles_across_providers() {
    let rows = vec![
        row("101", "11", "БЕРСЕРК", "2022-02-04"),
        row("mc-a-1", "mc-b-11", "БЕРСЕРК", "2022-02-19"),
        row("ne-a-21", "ne-b-22", "БЕРСЕРК", "2022-02-04"),
    ];
    let enabled = HashSet::from(["11", "mc-b-11", "ne-b-22"]);
    let pairs = plan_scoped(&rows, &enabled, &BTreeMap::new(), &[], true, |_, _| true);
    assert_eq!(pairs.len(), 3);
}

#[test]
fn exact_titles_with_regional_date_drift_are_nominated_but_not_other_reissues() {
    let rows = vec![
        row("101", "11", "MOSTRO", "2026-02-04"),
        row("ne-a-21", "ne-b-22", "MOSTRO", "2026-02-10"),
        row("ne-a-22", "ne-b-22", "MOSTRO", "2026-02-20"),
    ];
    let enabled = HashSet::from(["11", "ne-b-22"]);
    let pairs = plan(&rows, &enabled, &BTreeMap::new(), &[]);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].1.id, "ne-a-21");
}

#[test]
fn a_busy_day_and_next_day_do_not_exclude_translated_candidates() {
    let rows = vec![
        row("101", "11", "Reimei Compass", "2026-02-04"),
        row("102", "11", "Nightbreak", "2026-02-04"),
        row("ne-a-21", "ne-b-22", "黎明Compass", "2026-02-05"),
        row("ne-a-22", "ne-b-22", "Nightbreak", "2026-02-05"),
    ];
    let enabled = HashSet::from(["11", "ne-b-22"]);
    let pairs = plan(&rows, &enabled, &BTreeMap::new(), &[]);
    assert!(pairs
        .iter()
        .any(|(a, b, _, _)| a.id == "101" && b.id == "ne-a-21"));
    assert!(pairs
        .iter()
        .any(|(a, b, _, _)| a.id == "102" && b.id == "ne-a-22"));
    assert!(plan(&rows, &HashSet::from(["11"]), &BTreeMap::new(), &[]).is_empty());
}
#[test]
fn translated_single_can_have_two_regionally_different_release_days() {
    let rows = vec![
        row("267121032", "11", "Ashura-chan", "2021-10-26"),
        row("ne-a-135367182", "ne-b-22", "阿修羅ちゃん", "2021-10-28"),
        row(
            "ne-a-245701043",
            "ne-b-22",
            "阿修羅ちゃん (Cover)",
            "2021-10-28",
        ),
        row("ne-a-135367183", "ne-b-22", "阿修羅ちゃん", "2021-11-15"),
    ];
    let pairs = plan(
        &rows,
        &HashSet::from(["11", "ne-b-22"]),
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].1.id, "ne-a-135367182");
}

#[test]
fn long_discography_is_not_truncated_to_the_first_48_pairs() {
    let mut rows = Vec::new();
    let start = time::Date::from_calendar_date(2010, time::Month::January, 1).unwrap();
    for i in 0..80 {
        let day = (start + time::Duration::days(i * 14)).to_string();
        rows.push(row(
            &format!("{}", 1000 + i),
            "11",
            &format!("Soundtrack {i}"),
            &day,
        ));
        rows.push(row(
            &format!("ne-a-{}", 2000 + i),
            "ne-b-22",
            &format!("原声音乐 {i}"),
            &day,
        ));
    }
    let enabled = HashSet::from(["11", "ne-b-22"]);
    let pairs = plan(&rows, &enabled, &BTreeMap::new(), &[]);
    assert_eq!(pairs.len(), 80);
    assert!(pairs.len() <= PAIR_LIMIT);
}

#[test]
fn established_editions_do_not_waste_review_slots_on_occupied_sources() {
    let rows = vec![
        row("101", "11", "Soundtrack", "2026-02-04"),
        row("mc-a-21", "mc-b-22", "Soundtrack", "2026-02-04"),
        row("ne-a-31", "ne-b-33", "原声音乐", "2026-02-04"),
        row("ne-a-32", "ne-b-33", "原声音乐", "2026-02-04"),
    ];
    let enabled = HashSet::from(["11", "mc-b-22", "ne-b-33"]);
    let known = BTreeMap::from([
        ("101".into(), "101".into()),
        ("ne-a-31".into(), "101".into()),
    ]);
    let pairs = plan(&rows, &enabled, &known, &[]);
    assert!(!pairs
        .iter()
        .any(|(a, b, _, _)| pair_key(&a.id, &b.id) == pair_key("101", "ne-a-32")));
    assert!(pairs
        .iter()
        .any(|(a, b, _, _)| pair_key(&a.id, &b.id) == pair_key("mc-a-21", "ne-a-31")));
}

#[test]
fn guest_card_requires_a_track_with_exact_artist_credit() {
    let a = row("111", "11", "Triple Threat", "2026-10-22");
    let mut b = row(
        "ne-a-413087578",
        "ne-b-22",
        "绝区零-Triple Threat",
        "2026-10-22",
    );
    let owner = b.0.artist.clone().unwrap();
    b.0.artist.as_mut().unwrap().id = "ne-b-94007859".into();
    let lead = b.0.artist.clone().unwrap();
    let mut track = crate::metadata::deezer::DiscoveryTrack {
        id: "ne-t-100".into(),
        title: "Triple Threat".into(),
        artist: lead,
        contributors: Some(vec![owner]),
        album: Some(b.0.clone()),
        duration_ms: 180_000,
        explicit: None,
        search_aliases: None,
    };
    let rows = vec![a, b];
    let sources = HashSet::from(["11", "ne-b-22"]);
    assert!(plan(&rows, &sources, &BTreeMap::new(), &[]).is_empty());
    assert_eq!(
        plan(&rows, &sources, &BTreeMap::new(), &[track.clone()]).len(),
        1
    );
    track.id = "100".into();
    assert!(plan(&rows, &sources, &BTreeMap::new(), &[track]).is_empty());
}

#[test]
fn regional_ep_single_can_be_nominated_across_two_weeks() {
    let mut a = row(
        "289472802",
        "11",
        "Genshin Impact - Fleeting Colors in Flight EP (Original Game Soundtrack)",
        "2022-01-31",
    );
    a.0.release_type = Some("ep".into());
    let b = row(
        "ne-a-138671335",
        "ne-b-22",
        "「飞彩镌流年」游戏原声EP专辑",
        "2022-01-15",
    );
    let rows = [a, b];
    let pairs = plan(
        &rows,
        &HashSet::from(["11", "ne-b-22"]),
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(pairs.len(), 1);
}

#[test]
fn focused_review_nominates_actual_link_up_bilingual_title_but_not_unrelated_cards() {
    assert!(embedded_title("Link Up", "绝区零-Link Up 血火相连"));
    assert!(embedded_title("Reimei Compass", "黎明Compass"));
    assert!(embedded_title(
        "ReDreaming Angel",
        "绝区零-ReDreaming Angel 复梦天使"
    ));
    assert!(!embedded_title(
        "Link Up",
        "原神-风的来信 A Letter From the Wind"
    ));
    assert!(!embedded_title("Up", "绝区零-Link Up 血火相连"));
}

#[test]
fn embedded_full_title_handles_subtitle_and_regional_year_boundary() {
    assert!(embedded_title(
        "Honkai: Star Rail - Experience the Paths Vol. 1 (Original Game Soundtrack)",
        "崩坏星穹铁道-行于命途1 Experience the Paths Vol.1"
    ));
    assert!(!embedded_title(
        "Honkai: Star Rail - Experience the Paths Vol. 2 (Original Game Soundtrack)",
        "崩坏星穹铁道-行于命途1 Experience the Paths Vol.1"
    ));
    assert!(!embedded_title(
        "Honkai: Star Rail - Experience the Paths Vol. 1 (Original Game Soundtrack)",
        "中文 原声 Original Game Soundtrack"
    ));
}

#[test]
fn search_considers_same_day_exact_releases_only_within_the_allowed_artist_group() {
    let rows = vec![
        row("101", "11", "Mirror", "2026-02-04"),
        row("ne-a-21", "ne-b-22", "Mirror", "2026-02-04"),
        row("ne-a-22", "ne-b-23", "Mirror", "2026-02-04"),
    ];
    let enabled = HashSet::from(["11", "ne-b-22", "ne-b-23"]);
    let pairs = plan_scoped(&rows, &enabled, &BTreeMap::new(), &[], true, |a, b| {
        a == "101" && b == "ne-a-21"
    });
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].1.id, "ne-a-21");
}
