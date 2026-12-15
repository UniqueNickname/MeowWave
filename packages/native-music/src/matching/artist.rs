//! Compare credits without splitting a catalog artist's compound name.
use super::{equivalent, normalize, versions};

// The discovery catalog may expose only the first artist of a collaboration.
// Permit a longer, explicitly separated credit only on the candidate side.
// Do not match a guest alone or a different main artist.
pub(crate) fn artist_matches(expected: &str, actual: &str) -> bool {
    if equivalent(expected, actual) || bilingual_name(expected, actual) {
        return true;
    }
    // Compare the entire expected name before interpreting separators. An
    // ampersand or comma within a catalog artist is not a collaboration.
    let lower = actual.to_ascii_lowercase();
    [
        ",",
        ";",
        " & ",
        " feat. ",
        " feat ",
        " ft. ",
        " featuring ",
        " × ",
        " x ",
    ]
    .into_iter()
    .any(|separator| {
        lower.match_indices(separator).any(|(index, _)| {
            equivalent(expected, actual[..index].trim())
                && !normalize(&actual[index + separator.len()..], false).is_empty()
                && !versions::has_alternate_marker(&actual[index + separator.len()..])
        })
    })
}

pub(crate) fn channel_name(value: &str) -> &str {
    let value = value.trim();
    for suffix in [
        " - topic",
        " – topic",
        " — topic",
        " official youtube channel",
        " official youtube",
        " official channel",
        " (music)",
    ] {
        let lower = value.to_lowercase();
        if lower.ends_with(suffix) {
            // ASCII suffix except for the dash; its byte length is unchanged.
            if let Some(prefix) = value.get(..value.len() - suffix.len()) {
                return prefix.trim();
            }
        }
    }
    value
}

// Permit explicitly paired script variants or letter-spaced branding, not
// arbitrary romanization or substring matches.
fn bilingual_name(expected: &str, actual: &str) -> bool {
    let compact = |name: &str| normalize(name, true).replace(' ', "");
    let expected_key = compact(expected);
    if expected_key.is_empty() {
        return false;
    }
    let spaced = |name: &str| {
        let words = normalize(name, false);
        words.split_whitespace().count() > 1
            && words
                .split_whitespace()
                .all(|word| word.chars().count() == 1)
    };
    let matches = |name: &str| {
        equivalent(expected, name)
            || ((spaced(expected) || spaced(name)) && compact(name) == expected_key)
    };
    if matches(actual) {
        return true;
    }
    for separator in [" / ", " [", " (", "【", "（", " "] {
        for (index, _) in actual.match_indices(separator) {
            let left = actual[..index].trim();
            let right = actual[index + separator.len()..]
                .trim_end_matches([']', ')', '】', '）'])
                .trim();
            if different_script(left, right) && (matches(left) || matches(right)) {
                return true;
            }
        }
    }
    false
}

// This is only evidence that a credit might be romanized, not identity.
pub(crate) fn different_script(left: &str, right: &str) -> bool {
    let latin = |s: &str| s.chars().any(|ch| ch.is_ascii_alphabetic());
    let japanese = |s: &str| {
        s.chars()
            .any(|ch| matches!(ch as u32, 0x3040..=0x30ff | 0x3400..=0x9fff))
    };
    (latin(left) && japanese(right)) || (japanese(left) && latin(right))
}
