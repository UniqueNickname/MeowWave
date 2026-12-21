use super::*;

fn artist(id: &str, name: &str) -> DiscoveryArtist {
    DiscoveryArtist {
        id: id.into(),
        name: name.into(),
        artwork: None,
        release_count: None,
    }
}

fn recording(
    id: &str,
    title: &str,
    owner: &DiscoveryArtist,
    co: Option<DiscoveryArtist>,
    isrc: Option<&str>,
) -> Recording {
    Recording {
        track: DiscoveryTrack {
            id: id.into(),
            title: title.into(),
            artist: owner.clone(),
            contributors: Some(co.into_iter().collect()),
            album: None,
            duration_ms: 143_000,
            explicit: None,
            search_aliases: None,
        },
        isrc: isrc.map(str::to_owned),
    }
}

#[test]
fn namesakes_and_a_single_common_collaboration_never_prove_identity() {
    let l = artist("1", "Becko");
    let r = artist("mc-b-1", "Becko");
    let a = recording(
        "20",
        "Fixture (feat. Guest)",
        &l,
        Some(artist("2", "Guest")),
        Some("GBUM72000001"),
    );
    let b = recording(
        "mc-t-20",
        "Fixture",
        &r,
        Some(artist("mc-b-2", "Guest")),
        Some("GBUM72000001"),
    );
    assert_eq!(
        compare(&l, &r, std::slice::from_ref(&a), std::slice::from_ref(&b)),
        Match::Separate
    );
    let mut changed = b.clone();
    changed.track.artist = artist("mc-b-2", "Guest");
    changed.track.contributors = Some(vec![r.clone()]);
    assert_eq!(compare(&l, &r, &[a], &[changed]), Match::Separate);
}

#[test]
fn corroborates_recordings_across_solo_and_guest_editions_not_albums() {
    let l = artist("1", "L");
    let r = artist("mc-b-1", "L");
    let mut left_other = recording("21", "Two", &artist("2", "Guest"), Some(l.clone()), None);
    let mut right_other = recording(
        "mc-t-21",
        "Two",
        &artist("mc-b-2", "Guest"),
        Some(r.clone()),
        None,
    );
    left_other.track.duration_ms += 500;
    let a = vec![recording("20", "One", &l, None, None), left_other];
    let mut b = vec![
        recording("mc-t-20", "One", &r, None, None),
        right_other.clone(),
    ];
    assert_eq!(compare(&l, &r, &a, &b), Match::Credits { recordings: 2 });
    right_other.track.title.push_str(" (Live)");
    b[1] = right_other;
    assert_eq!(compare(&l, &r, &a, &b), Match::Separate);
}

#[test]
fn partial_provider_credit_lists_do_not_vote_as_solo_appearances() {
    let left = artist("10", "Owner");
    let right = artist("mc-b-11", "Owner");
    let a = [
        recording("1", "First", &left, None, Some("GBUM72000001")),
        recording("2", "Second", &left, None, Some("GBUM72000002")),
    ];
    let mut b = [
        recording("mc-t-1", "First", &right, None, Some("GBUM72000001")),
        recording("mc-t-2", "Second", &right, None, Some("GBUM72000002")),
    ];
    b[0].track.contributors = None;
    assert_eq!(compare(&left, &right, &a, &b), Match::Separate);
}

#[test]
fn two_independent_codes_are_evidence_but_conflicting_codes_veto() {
    let l = artist("1", "Name");
    let r = artist("mc-b-1", "Name");
    let fixture = |artist, prefix: &str| {
        ["GBUM72000001", "GBUM72000002"]
            .iter()
            .enumerate()
            .map(|(index, code)| {
                recording(
                    &format!("{prefix}{index}"),
                    &format!("Cue {index}"),
                    artist,
                    None,
                    Some(code),
                )
            })
            .collect::<Vec<_>>()
    };
    let a = fixture(&l, "21");
    let mut b = fixture(&r, "mc-t-21");
    assert_eq!(
        compare(&l, &r, &a, &b),
        Match::Identifiers { recordings: 2 }
    );
    b[1].isrc = Some("GBUM72000003".into());
    assert_eq!(compare(&l, &r, &a, &b), Match::Conflict);
}

#[test]
fn a_shared_code_does_not_identify_the_wrong_same_name_credit() {
    let left = artist("10", "Fixture Artist");
    let right = artist("mc-b-20", "Fixture Artist");
    let other = artist("mc-b-21", "Fixture Artist");
    let a = recording("1", "One", &left, None, Some("GBUM72000001"));
    let b = recording("mc-t-1", "One", &right, None, Some("GBUM72000001"));
    assert!(exact_pair(&left, &right, &a, &b));
    assert!(!exact_pair(&left, &other, &a, &b));
}
