//! Conservative review-only evidence from unverified uploads.
use unicode_normalization::UnicodeNormalization;

use crate::{
    matching::{self, equivalent, normalize, title_matches, versions},
    ExternalTrack, MusicProvider,
};

/// Karaoke without an explicit missing-vocal marker may be auditioned, not
/// verified. Never relax other recording-version distinctions.
pub fn review_versions_compatible(expected: &str, actual: &str) -> bool {
    if versions::compatible(expected, actual) {
        return true;
    }
    versions::markers(expected).is_empty() && versions::markers(actual) == ["karaoke"]
}

fn strip_labels(mut text: &str) -> &str {
    // Remove only recognized presentation labels at the edges, not arbitrary
    // bracketed text that might identify a different recording.
    let allowed = |label: &str| {
        matches!(
            normalize(label, false).as_str(),
            "ニコカラ"
                | "カラオケ"
                | "karaoke"
                | "ハモリ付き"
                | "ハモリあり"
                | "on vocal"
                | "with vocals"
                | "with harmonies"
                | "mv"
                | "music video"
                | "official music video"
                | "official audio"
                | "lyrics"
                | "lyric video"
        )
    };
    text = text.trim();
    loop {
        let mut next = text;
        for (open, close) in [('【', '】'), ('[', ']'), ('(', ')')] {
            if let Some((label, rest)) = text
                .strip_prefix(open)
                .and_then(|value| value.split_once(close))
            {
                if allowed(label) {
                    next = rest.trim();
                    break;
                }
            }
            if let Some((rest, label)) = text
                .strip_suffix(close)
                .and_then(|value| value.rsplit_once(open))
            {
                if allowed(label) {
                    next = rest.trim();
                    break;
                }
            }
        }
        if next == text {
            return text;
        }
        text = next;
    }
}

pub(super) fn score(
    artist: &str,
    title: &str,
    expected: u64,
    candidate: &ExternalTrack,
) -> Option<u8> {
    if candidate.provider != MusicProvider::Youtube
        || !candidate.provider.valid_id(&candidate.external_id)
        || !candidate
            .duration_ms
            .is_some_and(|actual| matching::duration_matches(expected, actual))
        || !review_versions_compatible(title, &candidate.title)
    {
        return None;
    }
    let raw: String = candidate.title.nfkc().collect();
    let raw = strip_labels(&raw);
    // Exact independent title and artist fields, in either order. Unlike
    // strict matching, the uploader need not be the performer.
    let explicit = ["/", " - ", " – ", " — ", " | ", " • "]
        .into_iter()
        .any(|separator| {
            raw.match_indices(separator).any(|(index, _)| {
                let left = strip_labels(&raw[..index]);
                let right = strip_labels(&raw[index + separator.len()..]);
                (equivalent(artist, left) && title_matches(title, right))
                    || (equivalent(artist, right) && title_matches(title, left))
            })
        });
    if !explicit {
        return None;
    }
    let karaoke = versions::markers(&candidate.title).contains(&"karaoke");
    Some(if karaoke { 45 } else { 75 })
}

#[cfg(test)]
mod tests {
    use crate::{matching::matches_track, source_assessment, ExternalTrack, MusicProvider};

    fn video(title: &str, duration: u64) -> ExternalTrack {
        ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "VJDRVEbAy4Y".into(),
            title: title.into(),
            channel: Some("天使のニコカラ".into()),
            artists: Vec::new(),
            duration_ms: Some(duration),
        }
    }

    #[test]
    fn alternate_upload_from_log_is_reviewable_but_never_verified() {
        let candidate = video("【 ニコカラ】BALALAIKA／ 9Lana【ハモリ付き】", 192_000);
        assert!(source_assessment::requires_review(
            "9Lana",
            "BALALAIKA",
            190_000,
            &candidate
        ));
        assert!(!matches_track("9Lana", "BALALAIKA", 190_000, &candidate));
        let ordinary = video("BALALAIKA／9Lana", 192_000);
        assert!(
            source_assessment::preview_score("9Lana", "BALALAIKA", 190_000, &ordinary)
                > source_assessment::preview_score("9Lana", "BALALAIKA", 190_000, &candidate)
        );
        let other = video("【カラオケ】別の曲／別の人【on vocal】", 181_000);
        assert!(source_assessment::preview_score("別の人", "別の曲", 180_000, &other).is_some());
    }

    #[test]
    fn alternate_upload_rejects_non_vocal_versions_and_other_recordings() {
        for title in [
            "【ニコカラ】BALALAIKA ／ 9Lana off vocal",
            "【ニコカラ】BALALAIKA／9Lana【オフボーカル】",
            "【ニコカラ】BALALAIKA／9Lana【歌なし】",
            "【ニコカラ】BALALAIKA／9Lana【ボーカルなし】",
            "【ニコカラ】BALALAIKA (Cover)／9Lana",
            "【ニコカラ】BALALAIKA Acoustic Ver.／9Lana",
            "【ニコカラ】BALALAIKA／Other",
            "【ニコカラ】GAME／9Lana",
            "BALALAIKA / 9Lana - ver. Lucien Lunaris",
            "【ピアノ楽譜】BALALAIKA／9Lana",
        ] {
            let candidate = video(title, 192_000);
            assert!(
                source_assessment::preview_score("9Lana", "BALALAIKA", 190_000, &candidate)
                    .is_none(),
                "{title}"
            );
        }
        let candidate = video("【ニコカラ】BALALAIKA／9Lana", 205_000);
        assert!(
            source_assessment::preview_score("9Lana", "BALALAIKA", 190_000, &candidate).is_none()
        );
    }
}
