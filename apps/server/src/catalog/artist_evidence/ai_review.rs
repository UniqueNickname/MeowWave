use super::*;
use search_cards::{label, version_input, MAX_TRACKS};

pub(crate) const SEMANTIC_DURATION_TOLERANCE_MS: u64 = 2_500;

pub(crate) fn card_versions_compatible(a: &str, b: &str) -> bool {
    !label(a).is_empty()
        && !label(b).is_empty()
        && localized::version_markers(&version_input(a))
            .eq(localized::version_markers(&version_input(b)))
}

/// The caller must establish a common primary artist and independent edition evidence.
/// The model cannot override a known edition, track or version conflict.
pub(crate) fn eligible(a: &Release, b: &Release, left_artist: &str, right_artist: &str) -> bool {
    rejection(a, b, left_artist, right_artist).is_none()
}

pub(crate) fn rejection(
    a: &Release,
    b: &Release,
    left_artist: &str,
    right_artist: &str,
) -> Option<&'static str> {
    review_rejection(a, b, left_artist, right_artist, false, false)
}

/// Semantic differences in names, guest credits, artwork and localized titles
/// are questions for the selected model. Preserve factual conflicts.
#[cfg(test)]
pub(crate) fn semantic_rejection(
    a: &Release,
    b: &Release,
    left_artist: &str,
    right_artist: &str,
) -> Option<&'static str> {
    semantic_rejection_with_regional_date(a, b, left_artist, right_artist, false)
}

pub(crate) fn semantic_rejection_with_regional_date(
    a: &Release,
    b: &Release,
    left_artist: &str,
    right_artist: &str,
    corroborated_title: bool,
) -> Option<&'static str> {
    review_rejection(a, b, left_artist, right_artist, true, corroborated_title)
}

fn review_rejection(
    a: &Release,
    b: &Release,
    left_artist: &str,
    right_artist: &str,
    semantic: bool,
    corroborated_title: bool,
) -> Option<&'static str> {
    let n = a.tracks.len();
    let day = |r: &Release| {
        time::Date::parse(
            r.date.as_deref()?,
            &time::format_description::well_known::Iso8601::DATE,
        )
        .ok()
    };
    let kinds = (a.kind.as_str(), b.kind.as_str());
    let same_kind = kinds.0 == kinds.1 && matches!(kinds.0, "album" | "single" | "ep");
    let kind_variant = matches!(kinds, ("single", "ep") | ("ep", "single"))
        || (n >= 5 && matches!(kinds, ("album", "ep") | ("ep", "album")));
    if !(1..=MAX_TRACKS).contains(&n) || n != b.tracks.len() {
        return Some("track_count");
    }
    let same_title = label(&a.title) == label(&b.title);
    if !day(a).zip(day(b)).is_some_and(|(x, y)| {
        let gap = (x - y).whole_days().abs();
        gap <= 1
            || (semantic
                && gap <= 31
                && x.year() == y.year()
                && kinds == ("single", "single")
                && same_title
                && n == 1
                && label(&a.tracks[0].title) == label(&b.tracks[0].title))
            || (semantic && corroborated_title && gap <= 31)
            || (semantic && kind_variant && n >= 2 && gap <= 31 && x.year() == y.year())
            || (gap <= 7
                && x.year() == y.year()
                && (semantic
                    || (same_title
                        && a.tracks
                            .iter()
                            .zip(&b.tracks)
                            .all(|(x, y)| label(&x.title) == label(&y.title)))))
    }) {
        return Some("release_date");
    }
    if label(&a.title).is_empty() || label(&b.title).is_empty() || !(same_kind || kind_variant) {
        return Some("edition_kind");
    }
    if localized::version_markers(&version_input(&a.title))
        .ne(localized::version_markers(&version_input(&b.title)))
    {
        return Some("release_version");
    }
    if a.standard_id
        .as_deref()
        .and_then(gtin)
        .zip(b.standard_id.as_deref().and_then(gtin))
        .is_some_and(|(x, y)| x != y)
    {
        return Some("barcode_conflict");
    }
    let mut previous = (0, 0);
    for (x, y) in a.tracks.iter().zip(&b.tracks) {
        let mut alias = y.clone();
        // Only the already-proved primary profile can supply a translated
        // credit alias. Different guest credits cannot be voted away.
        if x.credits
            .first()
            .is_some_and(|v| !label(left_artist).is_empty() && label(v) == label(left_artist))
            && alias
                .credits
                .first()
                .is_some_and(|v| !label(right_artist).is_empty() && label(v) == label(right_artist))
        {
            alias.credits[0].clone_from(&x.credits[0]);
        }
        if x.position <= previous
            || x.position != y.position
            || x.position.0 == 0
            || x.position.1 == 0
        {
            return Some("track_order");
        }
        if x.duration_ms == 0
            || y.duration_ms == 0
            || x.duration_ms.abs_diff(y.duration_ms)
                > if semantic {
                    SEMANTIC_DURATION_TOLERANCE_MS
                } else {
                    1000
                }
        {
            return Some("track_duration");
        }
        if label(&x.title).is_empty() || label(&y.title).is_empty() {
            return Some("track_title");
        }
        if (!semantic && !compatible_credits(x, &alias))
            || x.credits.is_empty()
            || y.credits.is_empty()
        {
            return Some("track_credits");
        }
        if localized::version_markers(&version_input(&x.title))
            .ne(localized::version_markers(&version_input(&y.title)))
        {
            return Some("track_version");
        }
        if x.isrc
            .as_deref()
            .filter(|s| valid_isrc(s))
            .zip(y.isrc.as_deref().filter(|s| valid_isrc(s)))
            .is_some_and(|(x, y)| x != y)
        {
            return Some("isrc_conflict");
        }
        previous = x.position;
    }
    None
}

/// Additional proof for editions with translated cover art, after every
/// hard check above. One track does not supply a distinctive fingerprint.
pub(crate) fn strong_track_list(a: &Release, b: &Release) -> bool {
    let n = a.tracks.len();
    if n < 5 || n != b.tracks.len() {
        return false;
    }
    let names: HashSet<_> = a
        .tracks
        .iter()
        .zip(&b.tracks)
        .filter_map(|(x, y)| {
            let name = label(&x.title);
            (!name.is_empty() && name == label(&y.title)).then_some(name)
        })
        .collect();
    let distinct: HashSet<_> = a.tracks.iter().map(|t| t.duration_ms / 1000).collect();
    names.len() >= 4 && names.len() * 5 >= n * 4 && distinct.len() >= 4
}

#[cfg(test)]
mod tests {
    use super::*;
    fn single(title: &str, credit: &str) -> Release {
        Release {
            title: title.into(),
            kind: "single".into(),
            date: Some("2026-09-09".into()),
            standard_id: None,
            tracks: vec![Track {
                title: title.into(),
                position: (1, 1),
                duration_ms: 180_000,
                credits: vec![credit.into()],
                isrc: None,
            }],
        }
    }
    #[test]
    fn a_distinct_full_tracklist_can_support_localized_artwork_but_not_an_ep_variant() {
        let mut a = single("Original Soundtrack", "Artist");
        a.kind = "album".into();
        a.tracks = (1..=5)
            .map(|i| Track {
                title: format!("Movement {i}"),
                position: (1, i),
                duration_ms: 180_000 + 1000 * u64::from(i),
                credits: vec!["Artist".into()],
                isrc: None,
            })
            .collect();
        let mut b = a.clone();
        b.title = "游戏原声带".into();
        assert!(eligible(&a, &b, "Artist", "Artist"));
        assert!(strong_track_list(&a, &b));
        b.tracks[0].title = "Movement 1 Live".into();
        assert!(!eligible(&a, &b, "Artist", "Artist"));
        b.tracks.truncate(4);
        assert!(!strong_track_list(&a, &b));
    }

    #[test]
    fn model_can_confirm_a_regional_single_with_matching_recording() {
        let a = single("БЕРСЕРК", "Artist");
        let mut b = a.clone();
        b.date = Some("2026-09-24".into());
        assert_eq!(semantic_rejection(&a, &b, "Artist", "Artist"), None);
        b.tracks[0].title = "Other".into();
        assert_eq!(
            semantic_rejection(&a, &b, "Artist", "Artist"),
            Some("release_date")
        );
    }

    #[test]
    fn a_week_of_storefront_date_drift_requires_exact_titles() {
        let a = single("MOSTRO", "Artist");
        let mut b = a.clone();
        b.date = Some("2026-09-15".into());
        assert!(eligible(&a, &b, "Artist", "Artist"));
        b.tracks[0].title = "Different song".into();
        assert_eq!(rejection(&a, &b, "Artist", "Artist"), Some("release_date"));
        assert!(!strong_track_list(&a, &b));
    }

    #[test]
    fn translated_single_is_eligible_but_wrong_version_credit_or_edition_is_not() {
        let a = single("Reimei Compass", "Mori Calliope");
        let mut b = single("黎明Compass", "森カリオペ");
        b.date = Some("2026-09-10".into());
        assert!(eligible(&a, &b, "Mori Calliope", "森カリオペ"));
        assert!(!eligible(&a, &b, "Other artist", "森カリオペ"));
        assert_eq!(
            semantic_rejection(&a, &b, "Other artist", "森カリオペ"),
            None
        );
        b.tracks[0].title.push_str(" Remix");
        assert!(!eligible(&a, &b, "Mori Calliope", "森カリオペ"));
        assert_eq!(
            semantic_rejection(&a, &b, "Mori Calliope", "森カリオペ"),
            Some("track_version")
        );
        b.tracks[0].title = b.title.clone();
        b.tracks[0].duration_ms += 1001;
        assert!(!eligible(&a, &b, "Mori Calliope", "森カリオペ"));
        b.tracks[0].duration_ms -= 1001;
        b.tracks.push(b.tracks[0].clone());
        assert!(!eligible(&a, &b, "Mori Calliope", "森カリオペ"));
    }
    #[test]
    fn model_card_accepts_realistic_storefront_duration_drift_but_not_other_versions() {
        for (title, translated, short, long) in [
            ("Episode X", "Episode X", 202_000, 203_817),
            ("MIRROR", "MIRROR", 178_000, 180_000),
            ("Kura Kura", "クラクラ", 191_000, 193_352),
        ] {
            let mut a = single(title, "Ado");
            let mut b = single(translated, "Ado");
            a.tracks[0].duration_ms = short;
            b.tracks[0].duration_ms = long;
            assert_eq!(semantic_rejection(&a, &b, "Ado", "Ado"), None);
            assert!(!eligible(&a, &b, "Ado", "Ado"));
            b.tracks[0].duration_ms = short + SEMANTIC_DURATION_TOLERANCE_MS + 1;
            assert_eq!(
                semantic_rejection(&a, &b, "Ado", "Ado"),
                Some("track_duration")
            );
            b.tracks[0].duration_ms = long;
            b.tracks[0].title.push_str(" (Live)");
            assert_eq!(
                semantic_rejection(&a, &b, "Ado", "Ado"),
                Some("track_version")
            );
        }
    }
    #[test]
    fn translated_single_date_drift_is_only_accepted_by_semantic_review() {
        let mut a = single("Ashura-chan", "Ado");
        let mut b = single("阿修羅ちゃん", "Ado");
        a.date = Some("2021-10-26".into());
        b.date = Some("2021-10-28".into());
        assert_eq!(semantic_rejection(&a, &b, "Ado", "Ado"), None);
        assert!(!eligible(&a, &b, "Ado", "Ado"));
        b.date = Some("2021-11-15".into());
        assert_eq!(
            semantic_rejection(&a, &b, "Ado", "Ado"),
            Some("release_date")
        );
    }
    #[test]
    fn harmonic_accompaniment_and_instrumental_are_distinct_but_translated() {
        let mut a = single("Flares of the Blazing Sun", "HOYO-MiX");
        let mut b = single("耀斑", "HOYO-MiX");
        let left = [
            "Flares of the Blazing Sun",
            "Flares of the Blazing Sun (Instrumental)",
            "Flares of the Blazing Sun (Harmonic Accompaniment)",
        ];
        let right = ["耀斑", "耀斑（伴奏）", "耀斑（和声伴奏）"];
        a.tracks = left
            .iter()
            .enumerate()
            .map(|(i, t)| Track {
                title: (*t).into(),
                position: (1, i as u16 + 1),
                duration_ms: 213_000,
                credits: vec!["HOYO-MiX".into()],
                isrc: None,
            })
            .collect();
        b.tracks = right
            .iter()
            .enumerate()
            .map(|(i, t)| Track {
                title: (*t).into(),
                position: (1, i as u16 + 1),
                duration_ms: 213_691,
                credits: vec!["HOYO-MiX".into()],
                isrc: None,
            })
            .collect();
        assert_eq!(semantic_rejection(&a, &b, "HOYO-MiX", "HOYO-MiX"), None);
        b.tracks[2].title = "耀斑（伴奏）".into();
        assert_eq!(
            semantic_rejection(&a, &b, "HOYO-MiX", "HOYO-MiX"),
            Some("track_version")
        );
    }

    #[test]
    fn one_track_ep_and_single_are_the_same_card_when_other_evidence_matches() {
        let mut a = single("Fleeting Colors in Flight", "HOYO-MiX");
        let mut b = a.clone();
        a.kind = "ep".into();
        assert_eq!(semantic_rejection(&a, &b, "HOYO-MiX", "HOYO-MiX"), None);
        b.tracks.push(b.tracks[0].clone());
        assert_eq!(
            semantic_rejection(&a, &b, "HOYO-MiX", "HOYO-MiX"),
            Some("track_count")
        );
    }
    #[test]
    fn real_regional_ep_single_with_same_full_tracklist_can_be_reviewed() {
        let mut a = single("Fleeting Colors in Flight EP", "HOYO-MiX");
        let mut b = single("「飞彩镌流年」游戏原声EP专辑", "HOYO-MiX");
        a.kind = "ep".into();
        a.date = Some("2022-01-31".into());
        b.date = Some("2022-01-15".into());
        let left = [
            "Devastation and Redemption",
            "Myriad of Lights",
            "Devastation and Redemption (Instrumental Original Soundtrack)",
        ];
        let right = [
            "神女劈观·唤情 Devastation and Redemption",
            "华灯星聚 Myriad of Lights",
            "神女劈观·唤情 Devastation and Redemption (无人声纯器乐版)",
        ];
        for (list, release) in [(left, &mut a), (right, &mut b)] {
            release.tracks = list
                .iter()
                .enumerate()
                .map(|(i, t)| Track {
                    title: (*t).into(),
                    position: (1, i as u16 + 1),
                    duration_ms: [160_940, 248_021, 160_940][i],
                    credits: vec!["HOYO-MiX".into()],
                    isrc: None,
                })
                .collect();
        }
        assert_eq!(semantic_rejection(&a, &b, "HOYO-MiX", "HOYO-MiX"), None);
        b.tracks.truncate(2);
        assert_eq!(
            semantic_rejection(&a, &b, "HOYO-MiX", "HOYO-MiX"),
            Some("track_count")
        );
    }
}
