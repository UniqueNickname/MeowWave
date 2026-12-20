use super::*;

fn album(title: &str, day: &str, offset: u64) -> Release {
    Release {
        title: title.into(),
        kind: "album".into(),
        date: Some(day.into()),
        standard_id: None,
        tracks: (0..3)
            .map(|index| Track {
                title: format!("{title} {index}"),
                position: (1, index + 1),
                duration_ms: 183_000 + offset + u64::from(index) * 2_000,
                credits: vec!["Aíkko".into()],
                isrc: None,
            })
            .collect(),
    }
}

#[test]
fn independent_releases_confirm_overlap_without_requiring_full_catalogs() {
    let first = vec![
        album("W", "2020", 0),
        album("X", "2021-01-01", 0),
        album("Y", "2022-01-02", 0),
    ];
    let second = vec![
        album("X", "2021", 200),
        album("Y", "2022-01", 600),
        album("Z", "2023", 0),
    ];
    assert_eq!(compare(&first, &second), Some(Evidence::MultipleReleases));
}

#[test]
fn one_album_with_matching_title_and_tracklist_is_not_identity() {
    let one = album("X", "2021-01-01", 0);
    assert_eq!(
        compare(std::slice::from_ref(&one), std::slice::from_ref(&one)),
        None
    );
}

#[test]
fn one_release_requires_independent_standard_ids_and_ordered_content() {
    let mut left = album("X", "2021", 0);
    left.standard_id = Some("5034504164406".into());
    left.tracks[0].isrc = Some("USABC2100001".into());
    left.tracks[1].isrc = Some("USABC2100002".into());
    let mut right = left.clone();
    assert_eq!(
        compare(std::slice::from_ref(&left), std::slice::from_ref(&right)),
        Some(Evidence::StandardIdentifiers)
    );
    right.tracks.swap(0, 1);
    assert_eq!(compare(&[left], &[right]), None);
}

#[test]
fn different_clips_or_release_dates_are_not_collapsed() {
    let a = album("X", "2021-01-01", 0);
    let b = album("Y", "2022-01-01", 0);
    let bad = album("Y", "2022-01-02", 0);
    let short = album("Y", "2022-01-01", 52_000);
    assert_eq!(compare(&[a.clone(), b.clone()], &[a.clone(), bad]), None);
    assert_eq!(compare(&[a.clone(), b], &[a, short]), None);
}

#[test]
fn multiple_editions_or_ambiguous_matches_do_not_count_twice() {
    let a = album("X", "2021", 0);
    let b = album("X", "2021-01", 100);
    assert_eq!(compare(&[a.clone(), b.clone()], &[a, b]), None);
}

#[test]
fn contradictory_recording_identifiers_override_matching_strings() {
    let a = album("X", "2021", 0);
    let mut b = album("Y", "2022", 0);
    b.tracks[0].isrc = Some("USABC2100001".into());
    let mut c = b.clone();
    c.tracks[0].isrc = Some("USABC2100002".into());
    assert_eq!(compare(&[a.clone(), b], &[a, c]), None);
}
