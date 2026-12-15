//! Presentation-only title forms. Require both a track credit and a matching
//! performer channel for generic delimiter-based formats.
use super::{artist_matches, channel_name, normalize, title_matches};
use crate::ExternalTrack;

fn theme_credit(value: &str) -> bool {
    let label = normalize(value, false);
    label.ends_with(" op")
        || label.ends_with(" ed")
        || label.ends_with("opening theme")
        || label.ends_with("ending theme")
        || label.ends_with("オープニングテーマ")
        || label.ends_with("エンディングテーマ")
}

fn presentation(value: &str) -> bool {
    matches!(
        normalize(value, false).as_str(),
        "music video"
            | "official music video"
            | "music clip"
            | "official music clip"
            | "official amv"
            | "collaboration movie"
            | "mv"
    ) || theme_credit(value)
}

fn strip_theme_parenthesis(value: &str) -> &str {
    let Some((base, label)) = value.strip_suffix(')').and_then(|v| v.rsplit_once('(')) else {
        return value;
    };
    let normalized = normalize(label, false);
    if (normalized.starts_with("tvアニメ")
        || normalized.starts_with("アニメ")
        || normalized.starts_with("from tv anime "))
        && (theme_credit(label)
            || normalized.ends_with("edテーマ")
            || normalized.ends_with("opテーマ"))
        && !super::versions::has_alternate_marker(label)
    {
        base.trim()
    } else {
        value
    }
}

fn strip_producer(value: &str) -> &str {
    let Some((base, suffix)) = value.strip_suffix(')').and_then(|v| v.rsplit_once('(')) else {
        return value;
    };
    let suffix = normalize(suffix, false);
    if suffix.starts_with("prod ") || suffix.starts_with("produced by ") {
        base.trim()
    } else {
        value
    }
}

pub(super) fn matches(artist: &str, title: &str, candidate: &ExternalTrack) -> bool {
    if !artist_matches(
        artist,
        channel_name(candidate.channel.as_deref().unwrap_or_default()),
    ) && !candidate
        .artists
        .iter()
        .any(|credit| artist_matches(artist, credit))
    {
        return false;
    }
    let raw = candidate.title.trim();
    for separator in [" / ", " - ", " – ", " — ", " | "] {
        let Some((left, right)) = raw.split_once(separator) else {
            continue;
        };
        if let Some((credit, label)) = right.split_once([':', '：']) {
            if artist_matches(artist, credit.trim())
                && title_matches(title, left.trim())
                && presentation(label)
            {
                return true;
            }
        }
        if artist_matches(artist, left.trim()) {
            if title_matches(title, strip_theme_parenthesis(right.trim())) {
                return true;
            }
            if let Some((name, label)) = right.split_once(" / ") {
                if title_matches(title, strip_producer(name.trim())) && presentation(label) {
                    return true;
                }
            }
            if let Some((name, label)) = right.rsplit_once(" [") {
                if title_matches(title, super::display_title(name.trim()))
                    && presentation(label.trim_end_matches(']'))
                {
                    return true;
                }
            }
        }
    }
    false
}
