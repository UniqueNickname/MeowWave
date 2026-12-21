use super::*;

pub(in crate::catalog) mod diagnostics;
const DURATION_TOLERANCE_MS: u64 = 2_500;

/// Explicit administrator decisions may reconcile translated labels, but they
/// cannot override a known version, track layout or standard-code conflict.
pub(in crate::catalog) fn manually_compatible_editions(a: &Release, b: &Release) -> bool {
    compatible_editions(a, b, |_, x, y| {
        x.duration_ms.abs_diff(y.duration_ms) <= DURATION_TOLERANCE_MS
    })
}

fn compatible_editions(
    a: &Release,
    b: &Release,
    durations: impl Fn(usize, &Track, &Track) -> bool,
) -> bool {
    use localized::version_markers;
    let dates = a.date.as_deref().zip(b.date.as_deref());
    let compatible_kind = a.kind == b.kind && matches!(a.kind.as_str(), "album" | "ep" | "single")
        || matches!(
            (a.kind.as_str(), b.kind.as_str()),
            ("single", "ep") | ("ep", "single")
        );
    compatible_kind
        && dates.is_none_or(|(x, y)| close_dates(x, y) || date_matches(x, y))
        && version_markers(&a.title).eq(version_markers(&b.title))
        && a.standard_id
            .as_deref()
            .and_then(gtin)
            .zip(b.standard_id.as_deref().and_then(gtin))
            .is_none_or(|(x, y)| x == y)
        && !a.tracks.is_empty()
        && a.tracks.len() == b.tracks.len()
        && a.tracks
            .iter()
            .zip(&b.tracks)
            .enumerate()
            .all(|(index, (x, y))| {
                x.position == y.position
                    && x.position.0 > 0
                    && x.position.1 > 0
                    && x.duration_ms > 0
                    && y.duration_ms > 0
                    && durations(index, x, y)
                    && compatible_credits(x, y)
                    && version_markers(&x.title).eq(version_markers(&y.title))
                    && x.isrc
                        .as_deref()
                        .filter(|id| valid_isrc(id))
                        .zip(y.isrc.as_deref().filter(|id| valid_isrc(id)))
                        .is_none_or(|(x, y)| x == y)
            })
}

/// Deezer supplies rounded seconds in album lists and may omit ISRCs.
/// A scarce outlier can be corroborated from its exact track-detail endpoint;
/// no exception for different storefront dates, labels, editions or lists.
pub(in crate::catalog) fn deezer_duration_outliers(
    deezer: &Release,
    peer: &Release,
) -> Option<Vec<usize>> {
    if deezer.kind != "album"
        || peer.kind != "album"
        || deezer.tracks.len() < 8
        || deezer
            .date
            .as_deref()
            .zip(peer.date.as_deref())
            .is_none_or(|(a, b)| a != b || a.len() != 10)
        || search_cards::label(&deezer.title) != search_cards::label(&peer.title)
        || search_cards::label(&deezer.title).is_empty()
    {
        return None;
    }
    let mut outliers = Vec::new();
    let mut titles = HashSet::new();
    for (index, (a, b)) in deezer.tracks.iter().zip(&peer.tracks).enumerate() {
        let label = search_cards::label(&a.title);
        if label.is_empty()
            || label != search_cards::label(&b.title)
            || a.credits
                .iter()
                .map(|credit| key(credit))
                .ne(b.credits.iter().map(|credit| key(credit)))
        {
            return None;
        }
        titles.insert(label);
        if a.duration_ms.abs_diff(b.duration_ms) > DURATION_TOLERANCE_MS {
            let expected = b.isrc.as_deref().filter(|code| valid_isrc(code))?;
            if a.duration_ms.abs_diff(b.duration_ms) > 3_500
                || peer
                    .tracks
                    .iter()
                    .filter(|track| track.isrc.as_deref() == Some(expected))
                    .count()
                    != 1
            {
                return None;
            }
            outliers.push(index);
            if outliers.len() > 2 {
                return None;
            }
        }
    }
    (!outliers.is_empty()
        && titles.len() >= 6
        && compatible_editions(deezer, peer, |index, x, y| {
            outliers.contains(&index)
                || x.duration_ms.abs_diff(y.duration_ms) <= DURATION_TOLERANCE_MS
        }))
    .then_some(outliers)
}

pub(in crate::catalog) fn corroborated_deezer_durations(deezer: &Release, peer: &Release) -> bool {
    deezer_duration_outliers(deezer, peer).is_some_and(|indices| {
        indices.into_iter().all(|index| {
            let a = &deezer.tracks[index];
            let b = &peer.tracks[index];
            a.isrc.as_deref().is_some_and(valid_isrc) && a.isrc == b.isrc
        })
    })
}

/// A durable decision remains valid across display translations, but not an
/// explicit current edition/version contradiction on two exact provider cards.
pub(in crate::catalog) fn compatible_card_editions(
    a: &crate::metadata::deezer::DiscoveryAlbum,
    b: &crate::metadata::deezer::DiscoveryAlbum,
) -> bool {
    let kinds = a.release_type.as_deref().zip(b.release_type.as_deref());
    kinds.is_none_or(|(x, y)| {
        x == y
            || matches!(
                (x, y),
                ("single", "ep") | ("ep", "single") | ("album", "ep") | ("ep", "album")
            )
    }) && localized::version_markers(&search_cards::version_input(&a.title)).eq(
        localized::version_markers(&search_cards::version_input(&b.title)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kyougen() -> (Release, Release) {
        let mut a = Release {
            title: "Kyougen".into(),
            kind: "album".into(),
            date: Some("2022-01-26".into()),
            standard_id: None,
            tracks: (1..=14)
                .map(|position| Track {
                    title: format!("Track {position}"),
                    position: (1, position),
                    duration_ms: 195_000 + u64::from(position) * 1_000,
                    credits: vec!["Fixture artist".into()],
                    isrc: None,
                })
                .collect(),
        };
        a.tracks[10].title = "Usseewa".into();
        a.tracks[10].duration_ms = 204_000;
        let mut b = a.clone();
        b.tracks[10].duration_ms = 206_893;
        b.tracks[10].isrc = Some("JPPO02002791".into());
        (a, b)
    }

    #[test]
    fn deezer_album_outlier_needs_matching_unique_exact_recording_code() {
        let (mut a, b) = kyougen();
        assert!(!manually_compatible_editions(&a, &b));
        assert_eq!(deezer_duration_outliers(&a, &b), Some(vec![10]));
        assert!(!corroborated_deezer_durations(&a, &b));
        a.tracks[10].isrc = Some("JPPO02009999".into());
        assert!(!corroborated_deezer_durations(&a, &b));
        a.tracks[10].isrc.clone_from(&b.tracks[10].isrc);
        assert!(corroborated_deezer_durations(&a, &b));
        let mut ambiguous = b.clone();
        ambiguous.tracks[0].isrc = b.tracks[10].isrc.clone();
        assert!(!corroborated_deezer_durations(&a, &ambiguous));
    }

    #[test]
    fn edition_context_cannot_be_overridden_by_a_recording_code() {
        let (mut a, b) = kyougen();
        a.tracks[10].isrc.clone_from(&b.tracks[10].isrc);
        let rejects = |changed: &Release| assert!(!corroborated_deezer_durations(&a, changed));
        let mut changed = b.clone();
        changed.title = "Kyougen (Live)".into();
        rejects(&changed);
        let mut changed = b.clone();
        changed.tracks.pop();
        rejects(&changed);
        let mut changed = b.clone();
        changed.tracks[10].duration_ms += 19_000;
        rejects(&changed);
        let mut changed = b.clone();
        changed.date = Some("2022-10-08".into());
        rejects(&changed);
        let mut changed = b.clone();
        changed.kind = "unknown".into();
        rejects(&changed);
        let mut changed = b.clone();
        changed.tracks[10].credits.push("Other performer".into());
        rejects(&changed);
        let mut changed = b.clone();
        changed.tracks[10].position = (1, 12);
        rejects(&changed);
    }
}
