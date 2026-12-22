use super::*;

pub(super) fn version_markers(title: &str) -> impl Iterator<Item = &'static str> {
    // The harmonic/accompaniment mix is distinct from the plain
    // instrumental. NetEase labels both with the substring 伴奏.
    let title = version_label(title)
        .replace("和声伴奏", "harmonic accompaniment")
        .replace("和聲伴奏", "harmonic accompaniment");
    [
        ("acoustic", &["acoustic", "アコースティック", "原声"][..]),
        (
            "instrumental",
            &[
                "instrumental",
                "インスト",
                "伴奏",
                "器乐版",
                "器樂版",
                "无人声",
                "無人聲",
            ],
        ),
        ("harmonic-accompaniment", &["harmonic accompaniment"]),
        ("remix", &["remix", "リミックス", "混音"]),
        ("live", &["live", "ライブ", "现场"]),
        ("deluxe", &["deluxe", "豪華", "豪华"]),
        ("demo", &["demo", "デモ"]),
        ("anime-size", &["anime size", "tv size", "アニメサイズ"]),
        ("cover", &["cover", "カバー", "翻唱"]),
        ("remaster", &["remaster", "リマスター"]),
        ("sped-up", &["sped up", "sped-up"]),
        ("slowed", &["slowed", "slowed down"]),
    ]
    .into_iter()
    .filter_map(move |(marker, variants)| {
        variants
            .iter()
            .any(|v| {
                if v.is_ascii() {
                    title.match_indices(v).any(|(index, word)| {
                        !title[..index].ends_with(|c: char| c.is_ascii_alphanumeric())
                            && !title[index + word.len()..]
                                .starts_with(|c: char| c.is_ascii_alphanumeric())
                    })
                } else {
                    title.contains(v)
                }
            })
            .then_some(marker)
    })
}

pub(crate) fn compatible_import_versions(
    left: &str,
    left_album: Option<&str>,
    right: &str,
    right_album: Option<&str>,
) -> bool {
    let markers = |title: &str, album: Option<&str>| {
        let mut out: std::collections::BTreeSet<_> =
            version_markers(&search_cards::version_input(title)).collect();
        if let Some(album) = album {
            // Album version context matters, but deluxe packaging alone
            // need not change the underlying recording.
            out.extend(
                version_markers(&search_cards::version_input(album))
                    .filter(|marker| *marker != "deluxe"),
            );
        }
        out
    };
    markers(left, left_album) == markers(right, right_album)
}

// A two-track vocal/instrumental edition can omit the second label when
// the first and second tracks otherwise repeat the same title. Treat that
// as a missing label, not permission to fold an instrumental single.
fn missing_instrumental_label(a: &Release, b: &Release, pos: usize) -> bool {
    if pos != 1 || a.tracks.len() != 2 || b.tracks.len() != 2 {
        return false;
    }
    let missing = |a: &Release, b: &Release| {
        let main = &a.tracks[0].title;
        let follow = &a.tracks[1].title;
        track_label(main) == track_label(follow)
            && version_markers(main).next().is_none()
            && version_markers(&b.tracks[0].title).next().is_none()
            && version_markers(&b.tracks[1].title).eq(["instrumental"])
    };
    missing(a, b) || missing(b, a)
}

pub(crate) enum Confirmation {
    Barcode,
    CoverRequired,
}

/// A localized original single on an already verified artist page can
/// straddle midnight. Only full primary-credit releases are admitted by
/// the caller. Track identity/edition checks still precede any cover check.
pub(crate) fn assess_adjacent_original_single(a: &Release, b: &Release) -> Option<Confirmation> {
    let day = |r: &Release| {
        time::Date::parse(
            r.date.as_deref()?,
            &time::format_description::well_known::Iso8601::DATE,
        )
        .ok()
    };
    let [x] = a.tracks.as_slice() else {
        return None;
    };
    let [y] = b.tracks.as_slice() else {
        return None;
    };
    if (day(a)? - day(b)?).whole_days().abs() != 1
        || a.kind != "single"
        || b.kind != "single"
        || search_cards::japanese_or_chinese(&a.title)
            == search_cards::japanese_or_chinese(&b.title)
        || x.position != (1, 1)
        || y.position != (1, 1)
        || x.duration_ms == 0
        || y.duration_ms == 0
        || x.duration_ms.abs_diff(y.duration_ms) > 500
        || x.credits.len() != 1
        || y.credits.len() != 1
        || !compatible_credits(x, y)
    {
        return None;
    }
    for (release, track) in [(a, x), (b, y)] {
        let title = version_label(&release.title);
        if title.is_empty()
            || title != version_label(&track.title)
            || version_markers(&release.title).next().is_some()
            || version_markers(&track.title).next().is_some()
        {
            return None;
        }
    }
    let barcodes = a
        .standard_id
        .as_deref()
        .and_then(gtin)
        .zip(b.standard_id.as_deref().and_then(gtin));
    let recordings = x
        .isrc
        .as_deref()
        .filter(|id| valid_isrc(id))
        .zip(y.isrc.as_deref().filter(|id| valid_isrc(id)));
    if barcodes.is_some_and(|(l, r)| l != r) || recordings.is_some_and(|(l, r)| l != r) {
        return None;
    }
    Some(if barcodes.is_some() || recordings.is_some() {
        Confirmation::Barcode
    } else {
        Confirmation::CoverRequired
    })
}

pub(crate) fn assess(a: &Release, b: &Release) -> Option<Confirmation> {
    let count = a.tracks.len();
    if count != b.tracks.len() || !(1..=100).contains(&count) {
        return None;
    }
    let day = |r: &Release| {
        time::Date::parse(
            r.date.as_deref()?,
            &time::format_description::well_known::Iso8601::DATE,
        )
        .ok()
    };
    let dates = day(a).zip(day(b))?;
    let delta = (dates.0 - dates.1).whole_days().abs();
    if !matches!(a.kind.as_str(), "album" | "ep" | "single")
        || !(a.kind == b.kind
            || (count > 1
                && matches!(
                    (a.kind.as_str(), b.kind.as_str()),
                    ("ep", "single") | ("single", "ep")
                )))
        || version_markers(&a.title).ne(version_markers(&b.title))
    {
        return None;
    }

    let codes = a
        .standard_id
        .as_deref()
        .and_then(gtin)
        .zip(b.standard_id.as_deref().and_then(gtin));
    if codes.is_some_and(|(x, y)| x != y) {
        return None;
    }
    // Artwork alone cannot distinguish a later reissue. A regional date
    // offset is admitted only with the same full barcode and known title.
    if delta > 0
        && (delta > 31
            || codes.is_none()
            || a.kind != b.kind
            || release_label(&a.title) != release_label(&b.title))
    {
        return None;
    }
    let mut previous = (0, 0);
    for (pos, (x, y)) in a.tracks.iter().zip(&b.tracks).enumerate() {
        if x.position <= previous
            || x.position != y.position
            || x.position.0 == 0
            || x.position.1 == 0
            || x.duration_ms == 0
            || y.duration_ms == 0
            || x.duration_ms.abs_diff(y.duration_ms) > 1000
            // A shared barcode and an exact release-level credit in each
            // catalog identify the same product even when a storefront has
            // translated the lead collaborator's name.
            || (codes.is_none() && !compatible_credits(x, y))
            || (version_markers(&x.title).ne(version_markers(&y.title))
                && !missing_instrumental_label(a, b, pos))
            || x.isrc
                .as_deref()
                .filter(|s| valid_isrc(s))
                .zip(y.isrc.as_deref().filter(|s| valid_isrc(s)))
                .is_some_and(|(c, d)| c != d)
        {
            return None;
        }
        previous = x.position;
    }
    Some(if codes.is_some() {
        Confirmation::Barcode
    } else {
        Confirmation::CoverRequired
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(title: &str, kind: &str, tracks: &[&str]) -> Release {
        Release {
            title: title.into(),
            kind: kind.into(),
            date: Some("2026-09-09".into()),
            standard_id: None,
            tracks: tracks
                .iter()
                .enumerate()
                .map(|(i, t)| Track {
                    title: (*t).into(),
                    position: (1, i as u16 + 1),
                    duration_ms: 190_000,
                    credits: vec!["Artist".into()],
                    isrc: None,
                })
                .collect(),
        }
    }

    #[test]
    fn localized_ep_needs_cover_or_barcode_and_never_matches_a_different_version() {
        let a = release("Rasen", "ep", &["Rasen", "Rasen Acoustic"]);
        let mut b = release("螺旋", "single", &["螺旋", "螺旋 アコースティック"]);
        assert!(matches!(assess(&a, &b), Some(Confirmation::CoverRequired)));
        b.tracks[1].title = "螺旋 Instrumental".into();
        assert!(assess(&a, &b).is_none());
        b.tracks.pop();
        assert!(assess(&a, &b).is_none());
    }

    #[test]
    fn matching_art_cannot_override_known_barcode_recording_or_duration_disagreement() {
        let mut a = release("Midnight Parade", "single", &["Midnight Parade"]);
        let mut b = release("ヨフケノパレエド", "single", &["ヨフケノパレエド"]);
        a.standard_id = Some("4547366802078".into());
        b.standard_id = a.standard_id.clone();
        assert!(matches!(assess(&a, &b), Some(Confirmation::Barcode)));
        b.standard_id = Some("4547366836509".into());
        assert!(assess(&a, &b).is_none());
        b.standard_id = None;
        a.tracks[0].isrc = Some("JPU902600152".into());
        b.tracks[0].isrc = Some("JPU902600153".into());
        assert!(assess(&a, &b).is_none());
        b.tracks[0].isrc = None;
        b.tracks[0].duration_ms += 1001;
        assert!(assess(&a, &b).is_none());
    }

    #[test]
    fn adjacent_localized_original_single_needs_art_or_exact_code_and_excludes_other_versions() {
        let a = release("Vivarium", "single", &["Vivarium"]);
        let mut b = release("ビバリウム", "single", &["ビバリウム"]);
        b.date = Some("2026-09-10".into());
        assert!(matches!(
            assess_adjacent_original_single(&a, &b),
            Some(Confirmation::CoverRequired)
        ));
        b.tracks[0].title = "別の歌".into();
        assert!(assess_adjacent_original_single(&a, &b).is_none());
        b.tracks[0].title = b.title.clone();
        b.tracks[0].duration_ms += 501;
        assert!(assess_adjacent_original_single(&a, &b).is_none());
        b.tracks[0].duration_ms = a.tracks[0].duration_ms;
        b.tracks[0].credits.push("A guest".into());
        assert!(assess_adjacent_original_single(&a, &b).is_none());
        b.tracks[0].credits.pop();
        b.kind = "ep".into();
        assert!(assess_adjacent_original_single(&a, &b).is_none());
        b.kind = "single".into();
        b.title.push_str(" ライブ");
        b.tracks[0].title.clone_from(&b.title);
        assert!(assess_adjacent_original_single(&a, &b).is_none());
        b.title = "ビバリウム".into();
        b.tracks[0].title.clone_from(&b.title);
        let mut a = a;
        a.tracks[0].isrc = Some("JPPO02600259".into());
        b.tracks[0].isrc = Some("JPPO02600260".into());
        assert!(assess_adjacent_original_single(&a, &b).is_none());
        b.tracks[0].isrc.clone_from(&a.tracks[0].isrc);
        assert!(matches!(
            assess_adjacent_original_single(&a, &b),
            Some(Confirmation::Barcode)
        ));
        b.tracks.push(b.tracks[0].clone());
        assert!(assess_adjacent_original_single(&a, &b).is_none());
    }

    #[test]
    fn regional_date_drift_needs_a_shared_barcode_and_identical_title() {
        let mut a = release("Aimai", "single", &["Aimai"]);
        let mut b = a.clone();
        b.date = Some("2026-09-23".into());
        assert!(assess(&a, &b).is_none());
        a.standard_id = Some("4547366730593".into());
        b.standard_id = a.standard_id.clone();
        assert!(matches!(assess(&a, &b), Some(Confirmation::Barcode)));
        b.title = "Aimai reissue".into();
        assert!(assess(&a, &b).is_none());
        b.title = a.title.clone();
        b.date = Some("2026-11-01".into());
        assert!(assess(&a, &b).is_none());
    }

    #[test]
    fn omitted_instrumental_suffix_is_only_tolerated_in_a_complete_two_track_edition() {
        let a = release("Single", "single", &["Song", "Song"]);
        let mut b = release("Single", "single", &["Song", "Song - Instrumental"]);
        assert!(matches!(assess(&a, &b), Some(Confirmation::CoverRequired)));
        b.tracks[1].title = "Song (Acoustic)".into();
        assert!(assess(&a, &b).is_none());
        let one = release("Single", "single", &["Song"]);
        let instrumental = release("Single", "single", &["Song - Instrumental"]);
        assert!(assess(&one, &instrumental).is_none());
    }
}
