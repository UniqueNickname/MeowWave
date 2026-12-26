//! Read-only edition evidence for the search cards, not durable catalog identity.
use super::*;

pub(crate) const MAX_TRACKS: usize = 150;

pub(crate) fn label(value: &str) -> String {
    super::super::search_key(value)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// Keep the full edition qualifier. Only expand the conventional abbreviation
// when it terminates an explicit parenthesized or bracketed qualifier.
pub(crate) fn track_title_label(value: &str) -> String {
    let v = value.trim();
    let open = if v.ends_with(')') {
        '('
    } else if v.ends_with(']') {
        '['
    } else {
        return label(value);
    };
    let Some((main, qualifier)) = v[..v.len() - 1].rsplit_once(open) else {
        return label(value);
    };
    let mut qualifier = label(qualifier);
    if qualifier == "ver" {
        qualifier = "version".into();
    } else if let Some(prefix) = qualifier.strip_suffix(" ver") {
        qualifier = format!("{prefix} version");
    }
    label(&format!("{main} {qualifier}"))
}

pub(crate) fn japanese_or_chinese(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}'))
}

#[derive(PartialEq, Eq)]
pub(crate) enum Match {
    Confirmed,
    CoverRequired,
    TranslationReview,
}

// A localized OST label is not the acoustic version marker. Strip it
// only for the version-marker comparison, not for title identity.
pub(super) fn version_input(value: &str) -> String {
    [
        "游戏原声",
        "遊戲原聲",
        "原声EP",
        "原聲EP",
        "原声带",
        "原聲帶",
        "原声集",
        "原聲集",
        "原声音乐",
        "原聲音樂",
    ]
    .into_iter()
    .fold(value.to_owned(), |text, term| text.replace(term, " "))
}

pub(crate) fn compare(a: &Release, b: &Release) -> Option<Match> {
    let n = a.tracks.len();
    if !(1..=MAX_TRACKS).contains(&n) || n != b.tracks.len() {
        return None;
    }
    let da = a.date.as_deref()?;
    let db = b.date.as_deref()?;
    // Date precision reported by a store is not permission to hide reissues.
    let day = |value: &str| {
        time::Date::parse(value, &time::format_description::well_known::Iso8601::DATE).ok()
    };
    if (day(da)? - day(db)?).whole_days().abs() > 1 {
        return None;
    }
    let names = (label(&a.title), label(&b.title));
    if names.0.is_empty()
        || names.1.is_empty()
        || localized::version_markers(&version_input(&a.title))
            .ne(localized::version_markers(&version_input(&b.title)))
    {
        return None;
    }
    let same_name = names.0 == names.1;
    let code_pair = a
        .standard_id
        .as_deref()
        .and_then(gtin)
        .zip(b.standard_id.as_deref().and_then(gtin));
    if code_pair.is_some_and(|(x, y)| x != y) {
        return None;
    }
    let typography_only =
        |x: &Track, y: &Track| track_title_label(&x.title) == track_title_label(&y.title);
    let mut titles = HashSet::new();
    let mut credited_tracks = 0;
    let mut all_titles = true;
    let mut matching_positions = 0;
    let mut distinct_durations = HashSet::new();
    let mut only_localized_differences = true;
    for (i, (x, y)) in a.tracks.iter().zip(&b.tracks).enumerate() {
        // The adapters validate full lists and order before flattening disc positions.
        let expected = (1, i as u16 + 1);
        if x.position != expected
            || y.position != expected
            || x.duration_ms == 0
            || y.duration_ms == 0
            || x.duration_ms.abs_diff(y.duration_ms) > 1_500
            || x.isrc
                .as_deref()
                .filter(|s| valid_isrc(s))
                .zip(y.isrc.as_deref().filter(|s| valid_isrc(s)))
                .is_some_and(|(x, y)| x != y)
            || localized::version_markers(&x.title).ne(localized::version_markers(&y.title))
        {
            return None;
        }
        if typography_only(x, y) && !track_title_label(&x.title).is_empty() {
            titles.insert(track_title_label(&x.title));
            matching_positions += 1;
        } else {
            all_titles = false;
            only_localized_differences &=
                japanese_or_chinese(&x.title) != japanese_or_chinese(&y.title);
        }
        credited_tracks += usize::from(compatible_credits(x, y));
        distinct_durations.insert(x.duration_ms / 1_000);
    }
    let same_kind = a.kind == b.kind && matches!(a.kind.as_str(), "album" | "ep" | "single");
    // Singles cannot provide multiple independent title anchors. For an exact
    // single, require the complete one-track proof and matching artwork.
    if n == 1
        && a.kind == "single"
        && same_kind
        && same_name
        && all_titles
        && matching_positions == 1
        && credited_tracks == 1
    {
        return Some(Match::CoverRequired);
    }
    // Store classifications can disagree even for an identical EP. Bandcamp
    // also omits the album/EP distinction. Neither substitutes for the
    // full ordered track list, exact credits and same day.
    let type_variant = da == db
        && n >= 5
        && matches!(
            (a.kind.as_str(), b.kind.as_str()),
            ("album", "ep")
                | ("ep", "album")
                | ("unknown", "album" | "ep")
                | ("album" | "ep", "unknown")
        );
    if same_name
        && all_titles
        && titles.len() >= 2
        && credited_tracks == n
        && (same_kind || type_variant)
    {
        return Some(Match::Confirmed);
    }
    // A localized title/credit is weak alone. Require cover evidence,
    // multiple shared distinct names and near-identical timing on every row.
    if same_kind
        && da == db
        && n >= 8
        && titles.len() >= 4
        && matching_positions * 3 >= n
        && credited_tracks >= 2.max(n / 5)
        && (same_name || japanese_or_chinese(&a.title) != japanese_or_chinese(&b.title))
        && only_localized_differences
        && a.tracks
            .iter()
            .zip(&b.tracks)
            .all(|(x, y)| x.duration_ms.abs_diff(y.duration_ms) <= 250)
    {
        return Some(Match::CoverRequired);
    }
    // Credits on different storefronts can be rendered in another script
    // or with different attribution order. For a long soundtrack accept
    // that disagreement only with the same dated title, matching artwork,
    // a distinctive full timing fingerprint and almost every title aligned.
    if same_kind
        && same_name
        && da == db
        && n >= 40
        && titles.len() >= 36
        && matching_positions * 100 >= n * 97
        && distinct_durations.len() * 2 >= n
    {
        return Some(Match::CoverRequired);
    }
    // Only consider a translation after every hard check above, with
    // matching ordered credits, distinctive timings and the same release day.
    if same_kind
        && da == db
        && n >= 5
        && credited_tracks == n
        && distinct_durations.len() >= 4
        && japanese_or_chinese(&a.title) != japanese_or_chinese(&b.title)
        && a.tracks
            .iter()
            .zip(&b.tracks)
            .all(|(x, y)| x.duration_ms.abs_diff(y.duration_ms) <= 250)
    {
        return Some(Match::TranslationReview);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score() -> Release {
        Release {
            title: "A Game: Original Soundtrack".into(),
            kind: "album".into(),
            date: Some("2024-04-24".into()),
            standard_id: None,
            tracks: (0..8)
                .map(|i| Track {
                    title: format!("Movement {i} (Theme)"),
                    position: (1, i + 1),
                    duration_ms: 150_000 + u64::from(i) * 1000,
                    credits: vec!["Composer".into()],
                    isrc: None,
                })
                .collect(),
        }
    }

    #[test]
    fn same_single_requires_full_matching_track_and_cover() {
        let mut a = score();
        a.kind = "single".into();
        a.tracks.truncate(1);
        let mut b = a.clone();
        assert!(compare(&a, &b) == Some(Match::CoverRequired));
        b.tracks[0].title = "A different song".into();
        assert!(compare(&a, &b).is_none());
    }

    #[test]
    fn a_full_matching_score_allows_punctuation_but_not_another_edition() {
        let a = score();
        let mut b = a.clone();
        b.title = "A Game Original Soundtrack".into();
        b.tracks[0].title = "Movement 0 - Theme".into();
        b.tracks[0].duration_ms += 1_033; // Seconds-only catalog rounding.
        assert!(compare(&a, &b) == Some(Match::Confirmed));
        b.tracks[0].title.push_str(" Acoustic");
        assert!(compare(&a, &b).is_none());
        b.tracks[0] = a.tracks[0].clone();
        b.tracks.pop();
        assert!(compare(&a, &b).is_none());
        b = a.clone();
        b.date = Some("2025-04-24".into());
        assert!(compare(&a, &b).is_none());
        b = a.clone();
        let mut x = a.clone();
        b.standard_id = Some("4984995907499".into());
        x.standard_id = Some("4582783639296".into());
        assert!(compare(&x, &b).is_none());
    }

    #[test]
    fn version_abbreviation_keeps_the_complete_qualifier() {
        let mut a = score();
        a.tracks[0].title = "Movement 0 (Game ver.)".into();
        let mut b = a.clone();
        b.tracks[0].title = "Movement 0 (Game Version)".into();
        assert!(compare(&a, &b) == Some(Match::Confirmed));
        b.tracks[0].title = "Movement 0".into();
        assert!(compare(&a, &b).is_none());
        b.tracks[0].title = "Movement 0 (Other Version)".into();
        assert!(compare(&a, &b).is_none());
        assert_ne!(
            track_title_label("Movement 0 (Live ver.)"),
            track_title_label("Movement 0 (Studio version)")
        );
    }

    #[test]
    fn assistant_translation_requires_consistent_timings_and_credits() {
        let a = score();
        let mut b = a.clone();
        b.title = "ゲーム音楽集".into();
        for (i, t) in b.tracks.iter_mut().enumerate() {
            t.title = format!("楽章 {i}");
        }
        assert!(compare(&a, &b) == Some(Match::TranslationReview));
        b.tracks[0].duration_ms += 251;
        assert!(compare(&a, &b).is_none());
        b.tracks[0].duration_ms -= 251;
        b.tracks[0].credits = vec!["Other".into()];
        assert!(compare(&a, &b).is_none());
    }
    #[test]
    fn translated_score_needs_a_cover_and_matching_full_list() {
        let a = score();
        let mut b = a.clone();
        b.title = "ゲーム音楽集".into();
        for (i, track) in b.tracks.iter_mut().enumerate() {
            if i > 1 {
                track.credits = vec!["作曲者".into()];
            }
            if i % 2 == 0 {
                track.title = format!("楽章 {i}");
            }
        }
        assert!(compare(&a, &b) == Some(Match::CoverRequired));
        b.tracks.swap(0, 1);
        assert!(compare(&a, &b).is_none());
    }

    #[test]
    fn a_translated_soundtrack_with_a_shared_timing_fingerprint_needs_cover() {
        let mut a = score();
        a.tracks = (0..21)
            .map(|i| Track {
                title: format!("Movement {i}"),
                position: (1, i + 1),
                duration_ms: 130_000 + u64::from(i) * 1200,
                credits: vec!["Composer".into()],
                isrc: None,
            })
            .collect();
        let mut b = a.clone();
        b.title = "游戏原声带".into();
        for (i, track) in b.tracks.iter_mut().enumerate().skip(9) {
            track.title = format!("乐章 {i}");
        }
        assert!(compare(&a, &b) == Some(Match::CoverRequired));
        b.title.push_str(" 现场");
        assert!(compare(&a, &b).is_none());
        b.title = "游戏原声带".into();
        b.tracks[20].duration_ms += 300;
        assert!(compare(&a, &b).is_none());
    }

    #[test]
    fn long_soundtrack_translated_credits_require_cover_and_complete_order() {
        let mut a = score();
        a.tracks = (0..110)
            .map(|i| Track {
                title: format!("Movement {i}"),
                position: (1, i + 1),
                duration_ms: 130_000 + u64::from(i) * 1200,
                credits: vec!["Composer".into()],
                isrc: None,
            })
            .collect();
        let mut b = a.clone();
        for track in &mut b.tracks {
            track.credits = vec!["作曲家".into()];
            track.duration_ms += 900;
        }
        b.tracks[10].title = "Aria".into();
        assert!(compare(&a, &b) == Some(Match::CoverRequired));
        b.tracks[11].title.push_str(" remix");
        assert!(compare(&a, &b).is_none());
        b.tracks[11].title = a.tracks[11].title.clone();
        b.tracks.truncate(100);
        assert!(compare(&a, &b).is_none());
    }
}
