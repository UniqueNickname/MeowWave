//! Recording matching facade shared by Client and Storage.
use crate::{ExternalTrack, MusicProvider};

mod artist;
mod identity;
mod normalization;
mod performer_cover;
mod presentation;
mod recording_credit;
#[cfg(test)]
mod regression;
mod theme_video;
mod title;
pub(crate) mod versions;
mod video_credit;

pub(crate) use artist::{artist_matches, channel_name, different_script};
pub use identity::matches_identity;
pub(crate) use normalization::{equivalent, normalize};
pub(crate) use title::{display_title, title_matches};

pub const DURATION_TOLERANCE_MS: u64 = 5_000;

/// A missing or invalid duration is not evidence that two recordings match.
pub fn duration_matches(expected: u64, actual: u64) -> bool {
    (1..=1_205_000).contains(&expected)
        && (1..=1_205_000).contains(&actual)
        && expected.abs_diff(actual) <= DURATION_TOLERANCE_MS
}

/// Alias paths must also preserve the canonical recording version.
pub fn versions_compatible(expected: &str, actual: &str) -> bool {
    versions::compatible(expected, actual)
}

/// Preserve canonical version gates, with a narrow source-only exception
/// for an explicit cover performed by the requested artist.
pub fn candidate_versions_compatible(artist: &str, title: &str, candidate: &ExternalTrack) -> bool {
    versions::compatible(title, &candidate.title)
        || performer_cover::matches(artist, title, candidate)
}

/// Compare metadata from a catalog provider (without video-title heuristics).
pub fn matches_metadata(
    artist: &str,
    title: &str,
    duration_ms: u64,
    candidate_artist: &str,
    candidate_title: &str,
    candidate_duration_ms: u64,
) -> bool {
    duration_matches(duration_ms, candidate_duration_ms)
        && versions::compatible(title, candidate_title)
        && artist_matches(artist, candidate_artist)
        && title_matches(display_title(title), display_title(candidate_title))
}

/// Automatic selection requires both independent gates.
pub fn matches_track(
    artist: &str,
    title: &str,
    duration_ms: u64,
    candidate: &ExternalTrack,
) -> bool {
    candidate
        .duration_ms
        .is_some_and(|actual| duration_matches(duration_ms, actual))
        && matches_identity(artist, title, candidate)
}

/// Rank already verified identities; a score never overrides a failed match.
pub fn source_rank(artist: &str, title: &str, duration_ms: u64, candidate: &ExternalTrack) -> u64 {
    if !matches_track(artist, title, duration_ms, candidate) {
        return 0;
    }
    let structured = candidate
        .artists
        .iter()
        .any(|credit| artist_matches(artist, credit));
    let channel = artist_matches(
        artist,
        channel_name(candidate.channel.as_deref().unwrap_or_default()),
    );
    let exact_title = title_matches(display_title(title), display_title(&candidate.title));
    let difference = candidate
        .duration_ms
        .unwrap_or(duration_ms)
        .abs_diff(duration_ms);
    100_000
        + u64::from(structured) * 40_000
        + u64::from(channel) * 20_000
        + u64::from(exact_title) * 10_000
        + 5_000_u64.saturating_sub(difference)
}

/// A YouTube soundtrack upload can identify the recording through its release
/// and track title when the channel is the uploader rather than the composer.
pub fn matches_release_track(
    artist: &str,
    title: &str,
    album: &str,
    duration_ms: u64,
    candidate: &ExternalTrack,
) -> bool {
    if matches_track(artist, title, duration_ms, candidate) {
        return true;
    }
    if !versions::compatible(title, &candidate.title)
        || candidate.provider != MusicProvider::Youtube
        || !candidate.provider.valid_id(&candidate.external_id)
        || !candidate
            .duration_ms
            .is_some_and(|actual| duration_matches(duration_ms, actual))
    {
        return false;
    }
    let album = normalize(album, true);
    let Some(release) = soundtrack_name(&album) else {
        return false;
    };
    let title = display_title(title);
    let upload = display_title(&candidate.title);
    let same_release = |credit: &str| {
        let credit = normalize(credit, true);
        soundtrack_name(&credit) == Some(release)
    };
    if identity::split_title_credit(upload).is_some_and(|(left, right)| {
        (same_release(left) && title_matches(title, right))
            || (same_release(right) && title_matches(title, left))
    }) {
        return true;
    }
    [('(', ')'), ('[', ']')].into_iter().any(|(open, close)| {
        upload
            .strip_suffix(close)
            .and_then(|upload| upload.rsplit_once(open))
            .is_some_and(|(name, credit)| title_matches(title, name) && same_release(credit))
    })
}

fn soundtrack_name(label: &str) -> Option<&str> {
    [" original soundtrack", " soundtrack", " ost"]
        .into_iter()
        .find_map(|suffix| label.strip_suffix(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[path = "theme_video.rs"]
    mod theme_video;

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
    fn soundtrack_upload_requires_the_track_release_and_duration() {
        let album = "Example Game Original Soundtrack";
        for title in [
            "Example Game Original Soundtrack - Reset",
            "Reset (Example Game Original Soundtrack)",
            "Reset - Example Game OST",
        ] {
            assert!(matches_release_track(
                "Composer",
                "Reset",
                album,
                182_000,
                &video(title, "Game music archive", 182_000),
            ));
        }
        for (title, duration) in [
            ("Reset", 182_000),
            ("Example Game 2 Original Soundtrack - Reset", 182_000),
            ("Example Game Original Soundtrack - Reset (Cover)", 182_000),
            ("Example Game Original Soundtrack - Reset (Live)", 182_000),
            ("Example Game Original Soundtrack - Reset inst", 182_000),
            ("Example Game Original Soundtrack - Reset", 188_000),
        ] {
            assert!(!matches_release_track(
                "Composer",
                "Reset",
                album,
                182_000,
                &video(title, "Game music archive", duration),
            ));
        }
    }

    #[test]
    fn presentation_aliases_do_not_change_recording_version() {
        for track in [
            video("K/DA - Song (M/V)", "Label", 180_000),
            video("Song", "KDAVEVO", 180_000),
            video("Ｓｏｎｇ (Official Audio)", "K/DA - Topic", 180_000),
        ] {
            assert!(matches_track("K/DA", "Song", 180_000, &track));
        }
        for track in [
            video("K/DA - Song (Live)", "Label", 180_000),
            video("K/DA - Song (Remix)", "Label", 180_000),
            video("K/DA - Song (Cover)", "Label", 180_000),
            video("Other - Song (M/V)", "Label", 180_000),
            video("K/DA - Song", "Label", 190_000),
            video("Song (Radio Edit)", "K/DA", 180_000),
        ] {
            assert!(!matches_track("K/DA", "Song", 180_000, &track));
        }
        assert!(matches_track(
            "K/DA",
            "Song (Remix)",
            180_000,
            &video("K/DA - Song (Remix)", "Label", 180_000)
        ));
    }

    #[test]
    fn creative_commons_label_is_not_a_recording_version() {
        let mut track = ExternalTrack {
            provider: MusicProvider::Netease,
            external_id: "3398330215".into(),
            title: "Born Of The Sky".into(),
            channel: None,
            artists: vec!["Scott Buckley".into()],
            duration_ms: Some(187_533),
        };
        let expected = "Born Of The Sky (CC-BY)";
        use crate::source_resolution::{SearchPlan, SearchPolicy};
        let plan = SearchPlan::new(
            "Scott Buckley",
            expected,
            187_000,
            [],
            None,
            SearchPolicy::Playback,
        );
        assert!(plan.matches(&track));
        assert!(matches_track("Scott Buckley", expected, 187_000, &track));
        assert!(!matches_track(
            "Different artist",
            expected,
            187_000,
            &track
        ));
        assert!(!matches_track("Scott Buckley", expected, 197_000, &track));
        track.title = "Born Of The Sky (Live) [CC BY 4.0]".into();
        assert!(!matches_track("Scott Buckley", expected, 187_000, &track));
        assert!(matches_track(
            "Scott Buckley",
            "Born Of The Sky (Live)",
            187_000,
            &track,
        ));
    }

    #[test]
    fn primary_artist_matches_explicit_collaboration_not_unrelated_versions() {
        for track in [
            video("Demon Mode", "Stileto, AViVA", 130_000),
            video("Demon Mode", "Stileto & AViVA", 131_000),
            video(
                "Stileto & AViVA - Demon Mode (Official Audio)",
                "CloudKid",
                131_000,
            ),
            video("Demon Mode (feat. AViVA)", "Stileto", 130_000),
        ] {
            assert!(matches_track("Stileto", "Demon Mode", 130_000, &track));
        }
        for track in [
            video("Demon Mode", "Other, Stileto", 130_000),
            video("Demon Mode (feat. AViVA Remix)", "Stileto", 130_000),
            video("Demon Mode (feat. AViVA) (Live)", "Stileto", 130_000),
            video("Demon Mode", "Stileto Tribute", 130_000),
            video("Demon Mode", "Stileto & AViVA", 140_000),
        ] {
            assert!(!matches_track("Stileto", "Demon Mode", 130_000, &track));
        }
        assert!(!matches_track(
            "Stileto & AViVA",
            "Demon Mode",
            130_000,
            &video("Demon Mode", "Stileto & Other", 130_000)
        ));
    }

    #[test]
    fn structured_credits_match_regardless_of_order_but_not_version() {
        let mut track = video("Reset", "Aya Ishihara, Takami Asano", 182_000);
        track.artists = vec!["Aya Ishihara".into(), "Takami Asano".into()];
        assert!(matches_track("Takami Asano", "Reset", 182_000, &track));
        assert!(!matches_track("Takami", "Reset", 182_000, &track));
        assert!(!matches_track("Takami Asano", "Reset", 190_000, &track));
        assert!(!matches_track(
            "Takami Asano & Other",
            "Reset",
            182_000,
            &track
        ));
        track.title = "Reset (Instrumental)".into();
        assert!(!matches_track("Takami Asano", "Reset", 182_000, &track));
    }

    #[test]
    fn metadata_and_audio_share_duration_and_identity_rules() {
        assert!(matches_metadata(
            "Кино",
            "Звёзды",
            180_000,
            "Кино",
            "Звезды",
            185_000
        ));
        assert!(!matches_metadata(
            "Кино",
            "Звёзды",
            180_000,
            "Кино",
            "Звезды (Live)",
            180_000
        ));
        assert!(!duration_matches(180_000, 185_001));
        assert!(!duration_matches(0, 0));
        assert!(!matches_metadata("", "Song", 180_000, "", "Song", 180_000));
    }
}
