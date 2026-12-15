//! Candidate confidence is not recording identity. Only the strict matcher
//! authorizes verified use; ambiguous candidates may be auditioned without confirmation.
use crate::{
    matching::{self, artist_matches, channel_name, equivalent, normalize, title_matches},
    search_trace, ExternalTrack, MusicProvider,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Assessment {
    pub confidence: &'static str,
    pub score: u8,
    pub reason: &'static str,
}

mod alternate;
pub use alternate::review_versions_compatible;

use crate::matching::versions::compatible;
pub(crate) use crate::matching::versions::has_alternate_marker;

fn segments(value: &str) -> Vec<&str> {
    // Split only at explicit presentation boundaries, not at arbitrary
    // punctuation inside artist and recording names.
    let mut result = vec![value];
    for separator in [
        " - ", " – ", " — ", " | ", " • ", " / ", "「", "」", "『", "』", "\"",
    ] {
        result = result
            .into_iter()
            .flat_map(|part| part.split(separator))
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
    }
    result
}

fn evidence(artist: &str, title: &str, candidate: &ExternalTrack) -> (bool, bool, bool) {
    let parts = segments(&candidate.title);
    let exact_title = parts.iter().any(|part| {
        title_matches(
            matching::display_title(title),
            matching::display_title(part),
        )
    });
    let channel = channel_name(candidate.channel.as_deref().unwrap_or_default());
    let credited = candidate
        .artists
        .iter()
        .any(|credit| artist_matches(artist, credit))
        || artist_matches(artist, channel)
        || parts.iter().any(|part| equivalent(artist, part));
    let raw = normalize(&candidate.title, false);
    let presentation = [
        "lyric video",
        "lyrics",
        "music video",
        "digital release",
        "ending theme",
        "opening theme",
    ]
    .iter()
    .any(|&label| raw.contains(label))
        || raw.contains("edテーマ")
        || raw.contains("opテーマ")
        || raw.contains("エンディングテーマ")
        || raw.contains("オープニングテーマ");
    (exact_title, credited, presentation)
}

pub fn assess(artist: &str, title: &str, expected: u64, candidate: &ExternalTrack) -> Assessment {
    let low = |score, reason| Assessment {
        confidence: "low",
        score,
        reason,
    };
    if !candidate.provider.valid_id(&candidate.external_id) {
        return low(0, "invalid_id");
    }
    let Some(actual) = candidate.duration_ms else {
        return low(0, "missing_duration");
    };
    if candidate.provider == MusicProvider::Soundcloud && actual == 30_000 && expected > 35_000 {
        return low(0, "possible_preview");
    }
    if !compatible(title, &candidate.title) {
        if let Some(score) = alternate::score(artist, title, expected, candidate) {
            return Assessment {
                confidence: "medium",
                score,
                reason: "unverified_karaoke_credit",
            };
        }
        return low(0, "version_mismatch_or_non_music");
    }
    let duration_ok = matching::duration_matches(expected, actual);
    if matching::matches_track(artist, title, expected, candidate) {
        let rank = matching::source_rank(artist, title, expected, candidate);
        let score = 90 + ((rank.saturating_sub(100_000) * 10 / 75_000).min(10) as u8);
        return Assessment {
            confidence: "high",
            score,
            reason: "matched",
        };
    }
    if matching::matches_identity(artist, title, candidate) {
        return low(60, "duration_mismatch");
    }
    let (exact_title, credited, presentation) = evidence(artist, title, candidate);
    if !exact_title {
        if let Some(score) = alternate::score(artist, title, expected, candidate) {
            return Assessment {
                confidence: "medium",
                score,
                reason: "unverified_upload_credit",
            };
        }
        return low(20, "title_mismatch_or_unparsed");
    }
    if !duration_ok {
        return low(35, "duration_mismatch");
    }
    // A structured artist and agreeing channel in another script can be a
    // romanized credit. Without a verified alias this is review only.
    if candidate.provider == MusicProvider::Youtube
        && title_matches(
            matching::display_title(title),
            matching::display_title(&candidate.title),
        )
        && candidate.artists.iter().any(|credit| {
            matching::different_script(artist, credit)
                && artist_matches(
                    credit,
                    channel_name(candidate.channel.as_deref().unwrap_or_default()),
                )
        })
    {
        return Assessment {
            confidence: "medium",
            score: 70,
            reason: "unverified_cross_script_credit",
        };
    }
    // A publisher's theme video may omit the performer, but its label
    // is not proof of identity. Never auto-select such a result.
    let channel = candidate.channel.as_deref().unwrap_or_default();
    let possible_publisher =
        normalize(channel, false).contains("official") || channel.contains("公式");
    if candidate.provider == MusicProvider::Youtube
        && presentation
        && (credited || possible_publisher)
    {
        return Assessment {
            confidence: "medium",
            score: if credited { 80 } else { 65 },
            reason: if credited {
                "unverified_presentation_credit"
            } else {
                "artist_credit_missing"
            },
        };
    }
    if let Some(score) = alternate::score(artist, title, expected, candidate) {
        return Assessment {
            confidence: "medium",
            score,
            reason: "unverified_upload_credit",
        };
    }
    low(
        40,
        if credited {
            "title_mismatch_or_unparsed"
        } else {
            "artist_mismatch_or_missing"
        },
    )
}

/// Reject obvious snippets and substantially different recordings from
/// automatic review suggestions. Explicit manual links remain available.
pub fn reviewable_duration(expected: u64, actual: u64) -> bool {
    (1_000..=1_205_000).contains(&actual)
        && (1_000..=1_200_000).contains(&expected)
        && actual.abs_diff(expected) <= (expected / 4).clamp(5_000, 60_000)
}

pub fn requires_review(
    artist: &str,
    title: &str,
    expected: u64,
    candidate: &ExternalTrack,
) -> bool {
    candidate
        .duration_ms
        .is_some_and(|actual| reviewable_duration(expected, actual))
        && assess(artist, title, expected, candidate).confidence == "medium"
}

/// Rank reviewable YouTube candidates for temporary playback only. Identity
/// evidence is stronger than ambiguous presentation credits; duration breaks ties.
pub fn preview_score(
    artist: &str,
    title: &str,
    expected: u64,
    candidate: &ExternalTrack,
) -> Option<(u8, std::cmp::Reverse<u64>)> {
    let actual = candidate.duration_ms?;
    if candidate.provider != MusicProvider::Youtube
        || !candidate.provider.valid_id(&candidate.external_id)
        || actual > 1_200_000
        || !reviewable_duration(expected, actual)
        || !review_versions_compatible(title, &candidate.title)
    {
        return None;
    }
    let score = if matching::matches_identity(artist, title, candidate) {
        90
    } else if requires_review(artist, title, expected, candidate) {
        assess(artist, title, expected, candidate).score
    } else {
        return None;
    };
    Some((score, std::cmp::Reverse(actual.abs_diff(expected))))
}

/// Keep the legacy flags and expose the more specific diagnostic alongside
/// them. An independently verified alias/release can establish identity.
pub fn trace_fields(
    artist: &str,
    title: &str,
    candidate: &ExternalTrack,
    expected: u64,
    identity_matches: bool,
    invalid_metadata: Option<&str>,
    matched: bool,
) -> serde_json::Value {
    let mut fields = search_trace::match_fields(
        candidate,
        expected,
        identity_matches,
        invalid_metadata,
        matched,
    );
    let assessment = assess(artist, title, expected, candidate);
    let (confidence, score, detail) = if let Some(reason) = invalid_metadata {
        ("low", 0, reason)
    } else if matched && assessment.confidence != "high" {
        ("high", 90, "verified_alias_or_release_match")
    } else if identity_matches && !matched && assessment.reason != "possible_preview" {
        ("low", 60, "duration_mismatch")
    } else {
        (assessment.confidence, assessment.score, assessment.reason)
    };
    fields["confidence"] = serde_json::json!(confidence);
    fields["score"] = serde_json::json!(score);
    fields["identity_detail"] = serde_json::json!(detail);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(title: &str, channel: &str, duration: u64) -> ExternalTrack {
        ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "abcdefghijk".into(),
            title: title.into(),
            channel: Some(channel.into()),
            artists: Vec::new(),
            duration_ms: Some(duration),
        }
    }

    #[test]
    fn ambiguous_log_candidates_need_explicit_review() {
        for (artist, title, expected, raw, channel, actual) in [
            (
                "Ado",
                "MAGIC",
                172_000,
                "Ado - MAGIC - Lyrics ( Romaji + English translation )",
                "Amaraa Tete",
                173_000,
            ),
            (
                "ZUTOMAYO",
                "TAIDADA",
                226_000,
                "「TAIDADA」(2024.10.4 Digital Release) | TVアニメ「ダンダダン」エンディングテーマ",
                "MBS Animation 公式チャンネル",
                227_000,
            ),
            (
                "Mori Calliope",
                "Go-Getters",
                195_000,
                "Suicide Squad ISEKAI Ending 1 • Go-getters • Mori Calliope / Sub.español • Lyrics",
                "xCherry_UwUx",
                196_000,
            ),
        ] {
            let candidate = video(raw, channel, actual);
            assert!(!matching::matches_track(
                artist, title, expected, &candidate
            ));
            assert!(
                requires_review(artist, title, expected, &candidate),
                "{raw}"
            );
        }
    }

    #[test]
    fn cross_script_credit_without_alias_requires_review() {
        let mut candidate = video("番", "karanoah", 190_000);
        candidate.artists = vec!["karanoah".into()];
        assert!(!matching::matches_track(
            "カラノア",
            "番",
            189_000,
            &candidate
        ));
        assert!(requires_review("カラノア", "番", 189_000, &candidate));
        assert!(!reviewable_duration(189_000, 39_000));
        assert!(reviewable_duration(193_000, 228_000));
    }

    #[test]
    fn preview_ranks_review_candidates_without_relaxing_strict_matching() {
        let exact_identity = video("MAGIC", "Ado - Topic", 184_000);
        let ambiguous = video(
            "Ado - MAGIC - Lyrics ( Romaji + English translation )",
            "Amaraa Tete",
            173_000,
        );
        assert!(!matching::matches_track(
            "Ado",
            "MAGIC",
            172_000,
            &exact_identity
        ));
        assert!(preview_score("Ado", "MAGIC", 172_000, &exact_identity).is_some());
        assert!(preview_score("Ado", "MAGIC", 172_000, &ambiguous).is_some());
        assert!(
            preview_score("Ado", "MAGIC", 172_000, &exact_identity)
                > preview_score("Ado", "MAGIC", 172_000, &ambiguous)
        );
        for candidate in [
            video("Song (Cover)", "Artist", 180_000),
            video("Song", "Other", 180_000),
            video("Song", "Artist", 30_000),
        ] {
            assert!(preview_score("Artist", "Song", 180_000, &candidate).is_none());
        }
    }

    #[test]
    fn alternate_versions_and_unrelated_uploads_are_not_review_suggestions() {
        for name in [
            "Artist - Song - Lyrics (Cover)",
            "Artist - Song - Lyrics (Off Vocal)",
            "Artist - Song - Lyrics (Reaction)",
            "Other - Song - Lyrics",
        ] {
            assert!(!requires_review(
                "Artist",
                "Song",
                180_000,
                &video(name, "Other", 180_000)
            ));
        }
        let mut preview = video("Song", "Artist", 30_000);
        preview.provider = MusicProvider::Soundcloud;
        preview.external_id = "123".into();
        assert_eq!(
            assess("Artist", "Song", 180_000, &preview).reason,
            "possible_preview"
        );
    }
}
