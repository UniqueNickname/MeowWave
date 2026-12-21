use super::*;

pub(crate) fn album_format_disagrees(left: Option<&str>, right: Option<&str>) -> bool {
    matches!(
        (left, right),
        (Some("album"), Some("single")) | (Some("single"), Some("album"))
    )
}

/// Evidence about the primary artist, never proof of an equivalent edition.
pub(super) fn storefront_album_format(left: &Release, right: &Release) -> bool {
    album_format_disagrees(Some(&left.kind), Some(&right.kind))
        && !title(left).is_empty()
        && title(left) == title(right)
        && left
            .date
            .as_deref()
            .zip(right.date.as_deref())
            .is_some_and(|(a, b)| close_dates(a, b))
        && left.tracks.len() == right.tracks.len()
        && (5..=100).contains(&left.tracks.len())
        && !left
            .standard_id
            .as_deref()
            .and_then(gtin)
            .zip(right.standard_id.as_deref().and_then(gtin))
            .is_some_and(|(a, b)| a != b)
        && ordered_overlap(&left.tracks, &right.tracks, version_label) == Some(true)
}

/// The shape of already verified evidence, not a score based on names.
pub(crate) fn has_full_album(a: &[Release], b: &[Release]) -> bool {
    a.iter().any(|left| {
        left.tracks.len() >= 5
            && b.iter().any(|right| {
                signature(left, right).is_some()
                    || comparable_editions(left, right).is_some()
                    || deluxe_overlap(left, right)
            })
    })
}

// A second album must corroborate independently, not be a repackaging of
// the same recordings. The caller supplies matched, observed release pairs.
pub(crate) fn independent_full_albums(left: &[Release], right: &[Release]) -> bool {
    let mut observed = Vec::<(String, HashSet<String>, bool)>::new();
    for (a, b) in left.iter().zip(right) {
        let format = storefront_album_format(a, b);
        if a.tracks.len() < 5
            || (!format && signature(a, b).is_none() && comparable_editions(a, b).is_none())
        {
            continue;
        }
        let name = family_label(&a.title);
        let recordings: HashSet<_> = a.tracks.iter().map(|t| version_label(&t.title)).collect();
        if recordings.len() < 5 {
            continue;
        }
        if observed.iter().any(|(other, tracks, other_format)| {
            !(*other_format && format) && name != *other && recordings.is_disjoint(tracks)
        }) {
            return true;
        }
        observed.push((name, recordings, format));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(title: &str, prefix: &str) -> Release {
        Release {
            title: title.into(),
            kind: "album".into(),
            date: Some("2025-04-10".into()),
            standard_id: None,
            tracks: (1..=5)
                .map(|index| Track {
                    title: format!("{prefix} {index}"),
                    position: (1, index),
                    duration_ms: 180_000,
                    credits: vec!["Test Artist".into()],
                    isrc: None,
                })
                .collect(),
        }
    }

    #[test]
    fn counts_only_nonoverlapping_complete_album_matches() {
        let a = release("First Album", "One");
        let b = release("Second Album", "Two");
        let reuse = release("First Album Retitled", "One");
        let mut truncated = b.clone();
        truncated.tracks.pop();
        assert!(independent_full_albums(
            &[a.clone(), b.clone()],
            &[a.clone(), b.clone()]
        ));
        assert!(!independent_full_albums(
            &[a.clone(), reuse.clone()],
            &[a.clone(), reuse]
        ));
        assert!(!independent_full_albums(&[a.clone(), b], &[a, truncated]));
    }

    #[test]
    fn store_category_disagreement_only_supports_artist_with_an_independent_release() {
        let first = release("Versions EP", "Alternate");
        let mut storefront = first.clone();
        storefront.kind = "single".into();
        storefront.tracks[0].title = "Alternate 1 - Live".into();
        let mut official = first.clone();
        official.tracks[0].title = "Alternate 1 (Live)".into();
        let independent = release("Studio Album", "Other");

        assert!(storefront_album_format(&official, &storefront));
        assert_eq!(compare(&[official.clone()], &[storefront.clone()]), None);
        assert!(!same_edition(&official, &storefront));
        assert!(!same_release_card_content(&official, &storefront));
        assert_eq!(
            compare(
                &[official.clone(), independent.clone()],
                &[storefront.clone(), independent.clone()]
            ),
            Some(Evidence::ParallelEditions)
        );
        assert!(independent_full_albums(
            &[official.clone(), independent.clone()],
            &[storefront.clone(), independent.clone()]
        ));

        let mut other_format = independent.clone();
        other_format.kind = "single".into();
        assert_eq!(
            compare(
                &[official.clone(), independent.clone()],
                &[storefront.clone(), other_format]
            ),
            None
        );

        let mut swapped = storefront.clone();
        swapped.tracks.swap(0, 1);
        let mut truncated = storefront.clone();
        truncated.tracks.pop();
        let mut wrong_credit = storefront.clone();
        wrong_credit.tracks[0].credits[0] = "Not the artist".into();
        let mut wrong_version = storefront.clone();
        wrong_version.tracks[0].title = "Alternate 1 - Acoustic".into();
        let mut too_long = storefront;
        too_long.tracks[0].duration_ms += 3_500;
        for invalid in [swapped, truncated, wrong_credit, wrong_version, too_long] {
            assert_eq!(
                compare(
                    &[official.clone(), independent.clone()],
                    &[invalid, independent.clone()]
                ),
                None
            );
        }
    }
}
