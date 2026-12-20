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

#[test]
fn regional_issues_with_feature_credits_can_identify_an_artist_but_are_not_one_edition() {
    let expanded = |title: &str| {
        let mut release = album(title, "2022-04-01", 0);
        let example = release.tracks[0].clone();
        for i in 4..=12 {
            release.tracks.push(Track {
                title: format!("{title} {}", i - 1),
                position: (1, i),
                ..example.clone()
            });
        }
        release.standard_id = Some("699618582215".into());
        release
    };
    let (x, y) = (expanded("First album"), expanded("Second album"));
    let alternate = |mut r: Release| {
        r.kind = "unknown".into();
        r.standard_id = Some("699618592108".into());
        r.tracks[4].title.push_str(" (feat. Guest)");
        r.tracks[4].credits.push("Guest".into());
        r.tracks[8].duration_ms += 5_800;
        r
    };
    let (alt_x, alt_y) = (alternate(x.clone()), alternate(y.clone()));
    assert_eq!(
        compare(std::slice::from_ref(&x), std::slice::from_ref(&alt_x)),
        None
    );
    assert_eq!(
        compare(&[x.clone(), y.clone()], &[alt_x.clone(), alt_y.clone()]),
        Some(Evidence::ParallelEditions)
    );
    assert!(!same_edition(&x, &alt_x));
    let mut different = alt_y.clone();
    different.tracks[0].title.push_str(" (Live)");
    assert_eq!(
        compare(&[x.clone(), y.clone()], &[alt_x.clone(), different]),
        None
    );
    let mut short = alt_y;
    short.tracks[0].duration_ms -= 20_000;
    assert_eq!(compare(&[x, y], &[alt_x, short]), None);
}

#[test]
fn original_and_deluxe_cores_identify_artists_but_not_release_editions() {
    let editions = |name: &str| {
        let mut original = album(name, "2022-04-01", 0);
        let sample = original.tracks[0].clone();
        for position in 4..=5 {
            original.tracks.push(Track {
                title: format!("{name} {position} - The Remix"),
                position: (1, position),
                ..sample.clone()
            });
        }
        let mut deluxe = original.clone();
        deluxe.title = format!("{name} (Deluxe Edition)");
        deluxe.date = Some("2023-05-16".into());
        deluxe.tracks[4].title = format!("{name} 5 (The Remix)");
        deluxe.tracks.push(Track {
            title: format!("{name} Bonus"),
            position: (1, 6),
            ..sample
        });
        (original, deluxe)
    };
    let (a, deluxe_a) = editions("First");
    let (b, mut deluxe_b) = editions("Second");
    assert!(!same_edition(&a, &deluxe_a));
    assert_eq!(
        compare(
            &[a.clone(), deluxe_b.clone()],
            &[deluxe_a.clone(), b.clone()]
        ),
        Some(Evidence::ParallelEditions)
    );
    deluxe_b.tracks[4].title = "Second 5 (Live)".into();
    assert_eq!(compare(&[a, deluxe_b], &[deluxe_a, b]), None);
}

#[test]
fn two_verified_singles_allow_a_one_day_shift_for_artist_identity_only() {
    let single = |name, date| {
        let mut release = album(name, date, 0);
        release.kind = "single".into();
        release.tracks.truncate(1);
        release
    };
    let a = single("Hunter", "2015-07-24");
    let b = single("Ryder or Riot", "2012-10-15");
    let a_shifted = single("Hunter", "2015-07-25");
    let mut b_shifted = single("Ryder or Riot", "2012-10-14");
    assert!(!same_edition(&a, &a_shifted));
    assert_eq!(
        compare(
            &[a.clone(), b.clone()],
            &[a_shifted.clone(), b_shifted.clone()]
        ),
        Some(Evidence::ParallelEditions)
    );
    b_shifted.date = Some("2012-10-13".into());
    assert_eq!(compare(&[a, b], &[a_shifted, b_shifted]), None);
}

#[test]
fn retailer_single_and_ep_cards_require_matching_full_content() {
    let mut single = album("A release", "2024-09-06", 0);
    single.kind = "single".into();
    single.standard_id = Some("5063466494511".into());
    let mut ep = single.clone();
    ep.kind = "ep".into();
    assert!(same_release_card_content(&single, &ep));
    assert!(!same_edition(&single, &ep));
    ep.tracks[1].title.push_str(" (acoustic)");
    assert!(!same_release_card_content(&single, &ep));
    ep.tracks.truncate(1);
    assert!(!same_release_card_content(&single, &ep));
}

#[test]
fn a_verified_full_album_requires_two_recording_codes_when_using_one_barcode() {
    let mut a = album("Album", "2022-12-15", 0);
    let sample = a.tracks[0].clone();
    for position in 4..=6 {
        a.tracks.push(Track {
            title: format!("Album track {position}"),
            position: (1, position),
            ..sample.clone()
        });
    }
    a.standard_id = Some("602448881823".into());
    let mut b = a.clone();
    b.tracks[5].credits.push("Guest".into());
    b.tracks[2].isrc = Some("JPPO02203973".into());
    b.tracks[3].isrc = Some("JPPO02204461".into());
    assert!(can_corroborate_isrc(&a, &b));
    a.tracks[2].isrc.clone_from(&b.tracks[2].isrc);
    assert!(!exact_album_recording_ids(&a, &b));
    a.tracks[3].isrc.clone_from(&b.tracks[3].isrc);
    assert!(exact_album_recording_ids(&a, &b));
    a.tracks[5].title.push_str(" (Live)");
    assert!(!exact_album_recording_ids(&a, &b));
}

#[test]
fn full_width_brackets_do_not_hide_the_same_recording_version() {
    let mut ordinary = album("Edition", "2022-02-22", 0);
    ordinary.tracks[0].title = "Recording (Instrumental)".into();
    let mut localized = ordinary.clone();
    localized.tracks[0].title = "Recording （Instrumental）".into();
    assert!(same_edition(&ordinary, &localized));
    localized.tracks[0].title = "Recording （Live）".into();
    assert!(!same_edition(&ordinary, &localized));
}

#[test]
fn translated_ep_needs_shared_barcode_and_independent_recording_ids() {
    let mut a = album("Edition", "2025-09-10", 0);
    a.kind = "ep".into();
    a.standard_id = Some("4547366770209".into());
    let mut b = a.clone();
    b.tracks[1].title = "別の表記".into();
    b.tracks[0].isrc = Some("USABC2100001".into());
    b.tracks[1].isrc = Some("USABC2100002".into());

    assert!(can_corroborate_isrc(&a, &b));
    assert!(
        !exact_album_recording_ids(&a, &b),
        "layout alone is not proof"
    );
    a.tracks[0].isrc = b.tracks[0].isrc.clone();
    a.tracks[1].isrc = b.tracks[1].isrc.clone();
    assert!(exact_album_recording_ids(&a, &b));
    assert!(
        !same_edition(&a, &b),
        "partial recording IDs are not an edition alias"
    );
    let barcode = b.standard_id.take();
    assert!(!exact_album_recording_ids(&a, &b));
    b.standard_id = barcode;
    b.tracks[2].isrc = Some("USABC2100003".into());
    a.tracks[2].isrc = Some("USABC2100004".into());
    assert!(!exact_album_recording_ids(&a, &b));
}

#[test]
fn typography_does_not_change_a_version_in_a_complete_localized_album() {
    let mut a = album("Edition", "2025-09-10", 0);
    for i in 0..2 {
        let mut track = a.tracks[i].clone();
        track.position.1 += 3;
        track.title += " (Acoustic)";
        a.tracks.push(track);
    }
    let mut b = a.clone();
    b.tracks[3].title = b.tracks[3].title.replace(" (Acoustic)", " - Acoustic");
    assert_eq!(comparable_editions(&a, &b), Some(false));
    b.tracks[3].title = b.tracks[3].title.replace("Acoustic", "Instrumental");
    assert_eq!(comparable_editions(&a, &b), None);
}
