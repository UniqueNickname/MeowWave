//! Spotify library exports contain primary artistName, not a complete credit list.
use super::{cache, name_key, TrackChoice, TrackInput};

fn clean_title(value: &str) -> String {
    let normalized = crate::catalog::search_key(value);
    let Some((title, tail)) = normalized
        .strip_suffix(')')
        .and_then(|t| t.rsplit_once('('))
    else {
        return normalized;
    };
    // Strip promotional programme names only, never edition/version labels.
    if [
        "op theme to ",
        "op theme for ",
        "op theme from ",
        "ed theme to ",
        "ed theme for ",
        "ed theme from ",
        "opening theme ",
        "ending theme ",
        "theme song for ",
        "theme song from ",
        "theme song to ",
    ]
    .iter()
    .any(|prefix| tail.starts_with(prefix))
    {
        title.trim_end_matches([' ', '-', '–', '—']).into()
    } else {
        normalized
    }
}

fn compact(value: &str) -> String {
    value.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn title_keys(value: &str) -> Vec<String> {
    let normalized = clean_title(value);
    let mut keys = vec![compact(&normalized)];
    // Some Japanese releases add a Latin transliteration after a dash.
    // Do not split ordinary same-script suffixes like "- Live" or "- Remix".
    if let Some((left, right)) = normalized.split_once(" - ") {
        use crate::catalog::artist_evidence::search_cards::japanese_or_chinese as east_asian;
        if east_asian(left) != east_asian(right) {
            keys.extend([compact(left), compact(right)]);
        }
    }
    keys.retain(|key| !key.is_empty());
    keys
}

pub(super) fn title_matches(left: &str, right: &str) -> bool {
    let right = title_keys(right);
    title_keys(left).iter().any(|key| right.contains(key))
}

pub(super) fn eligible(input: &TrackInput, track: &TrackChoice, index: &cache::Index) -> bool {
    if input.artists.len() != 1
        || !title_matches(&input.title, &track.title)
        || track.duration_ms == 0
        || input
            .duration_ms
            .is_some_and(|duration| duration.abs_diff(track.duration_ms) > 5000)
    {
        return false;
    }
    let requested = name_key(&input.artists[0]);
    track.artists.iter().any(|name| {
        let name = name_key(name);
        name == requested || (index.aliases.contains(&requested) && index.aliases.contains(&name))
    })
}

pub(super) fn matches(input: &TrackInput, track: &TrackChoice, index: &cache::Index) -> bool {
    eligible(input, track, index)
        && (input.duration_ms.is_some()
            || input
                .album
                .as_ref()
                .zip(track.album.as_ref())
                .is_some_and(|(a, b)| title_matches(a, b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::metadata_api::yandex_import::choice::rank;
    use meowwave_native_music::provider_registry::central::SourceId;
    use std::collections::HashSet;

    #[test]
    fn primary_credit_export_matches_promotional_and_typographic_titles() {
        for (source, published) in [
            (
                "ひかり - Hikari",
                "ひかり - Hikari - (OP Theme to Fixture Season 2)",
            ),
            ("Ｗ●ＲＫ", "W• R K"),
            ("堕天 - Daten", "堕天"),
        ] {
            let input = TrackInput {
                title: source.into(),
                artists: vec!["Fixture".into()],
                duration_ms: None,
                album: Some(source.into()),
            };
            let candidate = TrackChoice {
                id: "mc-t-1".into(),
                title: published.into(),
                artists: vec!["Fixture".into(), "Guest".into()],
                album: Some(published.into()),
                release_type: Some("single".into()),
                duration_ms: 180000,
                root: "fixture".into(),
                source: SourceId::Monochrome,
            };
            let mut index = cache::Index::new("fixture".into(), vec![], false);
            let unrelated = TrackChoice {
                id: "mc-t-2".into(),
                artists: vec!["Namesake".into()],
                ..candidate.clone()
            };
            let wrong_album = TrackChoice {
                id: "mc-t-3".into(),
                album: Some("Another album".into()),
                ..candidate.clone()
            };
            let live = TrackChoice {
                id: "mc-t-4".into(),
                title: format!("{published} (Live)"),
                ..candidate.clone()
            };
            index.tracks = vec![candidate, unrelated, wrong_album, live];
            let order = [SourceId::Monochrome];
            let ranked = rank(&input, &index, &order, false, &HashSet::new(), true);
            assert_eq!(
                ranked
                    .iter()
                    .map(|track| track.id.as_str())
                    .collect::<Vec<_>>(),
                ["mc-t-1", "mc-t-3"],
                "{source}"
            );
            assert!(matches(&input, ranked[0], &index));
            assert!(
                !matches(&input, ranked[1], &index),
                "album mismatch requires model review"
            );
            assert!(rank(&input, &index, &order, false, &HashSet::new(), false).is_empty());
            assert!(rank(&input, &index, &order, true, &HashSet::new(), true).is_empty());
        }
    }
}
