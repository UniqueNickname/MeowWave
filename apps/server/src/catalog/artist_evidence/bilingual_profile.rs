//! A conservative artist-identity signal when one catalog itself supplies
//! both original-script and Latin display titles. Not an edition merge rule.
use super::{
    compatible_credits, dates::close_dates, gtin, localized::version_markers, valid_isrc, Release,
};
use icu_normalizer::DecomposingNormalizer;
use icu_properties::{
    props::{GeneralCategory, GeneralCategoryGroup},
    CodePointMapData,
};

fn has_east_asian_script(title: &str) -> bool {
    title
        .chars()
        .filter(|ch| matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}'))
        .take(2)
        .count() == 2
}

fn latin_key(title: &str) -> String {
    let normalized = DecomposingNormalizer::new_nfkd().normalize(title);
    let categories = CodePointMapData::<GeneralCategory>::new();
    normalized
        .chars()
        .filter(|ch| !GeneralCategoryGroup::Mark.contains(categories.get(*ch)))
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn soundtrack_label(key: &str) -> &str {
    [
        " original game soundtrack",
        " game original soundtrack",
        " original soundtrack",
        " original trailer soundtrack",
        " ost",
    ]
    .into_iter()
    .find_map(|suffix| key.strip_suffix(suffix))
    .unwrap_or(key)
}

pub(crate) fn titles(a: &str, b: &str) -> bool {
    let (localized, other) = match (has_east_asian_script(a), has_east_asian_script(b)) {
        (true, false) => (a, b),
        (false, true) => (b, a),
        _ => return false,
    };
    if version_markers(localized).ne(version_markers(other)) {
        return false;
    }
    let local = latin_key(localized);
    let peer = latin_key(other);
    let (local, peer) = (soundtrack_label(&local), soundtrack_label(&peer));
    local.len() >= 12
        && local.split_whitespace().count() >= 3
        && (local == peer
            || peer
                .strip_suffix(local)
                .is_some_and(|prefix| prefix.ends_with(' ')))
}

/// Requires a complete and already provider-verified release credit on each
/// side, every slot/duration compatible, and at least 90% distinct, matching
/// provider-supplied Latin track titles. Caller still needs two independent
/// albums; never apply this to a short release, a cover, or just a name.
pub(crate) fn recordings(a: &Release, b: &Release) -> Option<std::collections::BTreeSet<String>> {
    if !titles(&a.title, &b.title)
        || a.kind != b.kind
        || !matches!(a.kind.as_str(), "album" | "ep")
        || !a
            .date
            .as_deref()
            .zip(b.date.as_deref())
            .is_some_and(|(x, y)| close_dates(x, y))
        || a.tracks.len() != b.tracks.len()
        || !(8..=100).contains(&a.tracks.len())
        || a.standard_id
            .as_deref()
            .and_then(gtin)
            .zip(b.standard_id.as_deref().and_then(gtin))
            .is_some_and(|(a, b)| a != b)
    {
        return None;
    }
    let mut matching = std::collections::BTreeSet::new();
    let mut previous = (0, 0);
    for (x, y) in a.tracks.iter().zip(&b.tracks) {
        if x.position != y.position
            || x.position <= previous
            || x.position.0 == 0
            || x.position.1 == 0
            || x.duration_ms == 0
            || y.duration_ms == 0
            || x.duration_ms.abs_diff(y.duration_ms) > 1500
            || !compatible_credits(x, y)
            || version_markers(&x.title).ne(version_markers(&y.title))
            || x.isrc
                .as_deref()
                .filter(|c| valid_isrc(c))
                .zip(y.isrc.as_deref().filter(|c| valid_isrc(c)))
                .is_some_and(|(a, b)| a != b)
        {
            return None;
        }
        previous = x.position;
        let (lx, ly) = (latin_key(&x.title), latin_key(&y.title));
        if !lx.is_empty() && lx == ly {
            matching.insert(lx);
        }
    }
    (matching.len() * 10 >= a.tracks.len() * 9).then_some(matching)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::artist_evidence::Track;

    fn release(localized: bool) -> Release {
        Release {
            title: if localized {
                "幻想-清风穿越森林 Forest of the Wind"
            } else {
                "Fantasy Game - Forest of the Wind (Original Game Soundtrack)"
            }
            .into(),
            kind: "album".into(),
            date: Some(
                if localized {
                    "2025-06-01"
                } else {
                    "2025-06-02"
                }
                .into(),
            ),
            standard_id: None,
            tracks: (1..=10)
                .map(|pos| Track {
                    title: if localized {
                        format!("虚构曲目 Étude {pos}")
                    } else {
                        format!("Etude {pos}")
                    },
                    position: (1, pos),
                    duration_ms: 180_000 + u64::from(pos) * 100 + if localized { 650 } else { 0 },
                    credits: vec!["Fixture Artist".into()],
                    isrc: None,
                })
                .collect(),
        }
    }

    #[test]
    fn matches_full_localized_ordered_recordings_without_treating_them_as_editions() {
        let a = release(true);
        let b = release(false);
        assert_eq!(recordings(&a, &b).unwrap().len(), 10);
        assert!(crate::catalog::artist_evidence::compare(&[a], &[b]).is_none());
    }

    #[test]
    fn rejects_incompatible_title_type_date_version_credits_and_order() {
        let a = release(true);
        let b = release(false);
        for mutant in [
            {
                let mut x = b.clone();
                x.title.push_str(" Deluxe");
                x
            },
            {
                let mut x = b.clone();
                x.date = Some("2025-06-04".into());
                x
            },
            {
                let mut x = b.clone();
                x.tracks[0].title.push_str(" (Live)");
                x
            },
            {
                let mut x = b.clone();
                x.tracks[0].credits = vec!["Other Artist".into()];
                x
            },
            {
                let mut x = b.clone();
                x.tracks.swap(1, 2);
                x
            },
            {
                let mut x = b.clone();
                x.tracks[0].duration_ms += 5000;
                x
            },
            {
                let mut x = b.clone();
                x.kind = "single".into();
                x
            },
            {
                let mut x = b.clone();
                x.tracks[0].title = "Other Track".into();
                x.tracks[1].title = "Another Track".into();
                x
            },
        ] {
            assert!(recordings(&a, &mutant).is_none());
        }
        assert!(!titles(
            "幻の森 Forest",
            "Forest (Original Game Soundtrack)"
        ));
        assert!(!titles(
            "幻想-清风穿越森林 Forest of the Wind Vol. 2",
            &b.title
        ));
    }
}
