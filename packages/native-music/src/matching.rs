//! Recording identity shared by Client and Storage; never merges catalog entities.
use unicode_normalization::UnicodeNormalization;

use crate::{ExternalTrack, MusicProvider};

pub const DURATION_TOLERANCE_MS: u64 = 5_000;

/// A missing or invalid duration is not evidence that two recordings match.
pub fn duration_matches(expected: u64, actual: u64) -> bool {
    (1..=1_205_000).contains(&expected)
        && (1..=1_205_000).contains(&actual)
        && expected.abs_diff(actual) <= DURATION_TOLERANCE_MS
}

fn normalize(value: &str, compact: bool) -> String {
    let mut result = String::new();
    let mut space = false;
    for ch in value.nfkc().flat_map(char::to_lowercase) {
        let ch = if ch == 'ё' { 'е' } else { ch };
        if compact && matches!(ch, '\'' | '’' | '.' | '/' | '\\') {
            continue;
        }
        if ch.is_alphanumeric() {
            if space && !result.is_empty() {
                result.push(' ');
            }
            result.push(ch);
            space = false;
        } else {
            space = true;
        }
    }
    result
}

fn equivalent(left: &str, right: &str) -> bool {
    [false, true].into_iter().any(|compact| {
        let left = normalize(left, compact);
        !left.is_empty() && left == normalize(right, compact)
    })
}

// The discovery catalog may expose only the first artist of a collaboration.
// Permit a longer, explicitly separated credit only on the candidate side.
// Do not match a guest alone or a different main artist.
fn primary_credit(value: &str) -> Option<&str> {
    // The separators contain only ASCII letters and punctuation. ASCII case
    // folding preserves byte offsets even when an artist name is non-ASCII.
    let lower = value.to_ascii_lowercase();
    let separators = [
        ",",
        ";",
        " & ",
        " feat. ",
        " feat ",
        " ft. ",
        " featuring ",
        " × ",
        " x ",
    ];
    let index = separators
        .iter()
        .filter_map(|separator| lower.find(separator))
        .min()?;
    let (main, rest) = value.split_at(index);
    if main.trim().is_empty() || normalize(rest, false).is_empty() {
        return None;
    }
    Some(main.trim())
}

fn artist_matches(expected: &str, actual: &str) -> bool {
    equivalent(expected, actual)
        || (primary_credit(expected).is_none()
            && primary_credit(actual).is_some_and(|main| equivalent(expected, main)))
}

// Strip an explicit guest credit only at the end of a title. Keep all version
// labels; an extra remix/live/cover marker must not disappear with the credit.
fn without_guest_credit(title: &str) -> Option<&str> {
    let (base, credit) = if title.ends_with(')') {
        title.rsplit_once('(')?
    } else if title.ends_with(']') {
        title.rsplit_once('[')?
    } else {
        return None;
    };
    let credit = normalize(credit, false);
    let mut words = credit.split_whitespace();
    if !matches!(words.next(), Some("feat" | "ft" | "featuring")) {
        return None;
    }
    let guests: Vec<_> = words.collect();
    if guests.is_empty()
        || guests.iter().any(|word| {
            matches!(
                *word,
                "live"
                    | "cover"
                    | "remix"
                    | "edit"
                    | "acoustic"
                    | "instrumental"
                    | "karaoke"
                    | "slowed"
                    | "sped"
                    | "demo"
                    | "reverb"
                    | "remaster"
                    | "clean"
                    | "censored"
                    | "nightcore"
                    | "extended"
                    | "version"
            )
        })
    {
        return None;
    }
    Some(base.trim_end())
}

// A trailing anime/theme credit is presentation metadata only when a video
// explicitly identifies itself as an official music video or audio upload.
// Never strip arbitrary subtitles, version markers or standalone TV-size tags.
fn theme_video_title(title: &str) -> &str {
    let title = title.trim();
    let Some((base, label)) = title.strip_suffix(']').and_then(|value| value.rsplit_once('[')) else {
        return title;
    };
    let label = normalize(label, false);
    let Some(theme) = label.strip_prefix("op theme to ")
        .or_else(|| label.strip_prefix("ed theme to "))
        .or_else(|| label.strip_prefix("opening theme to "))
        .or_else(|| label.strip_prefix("ending theme to "))
    else {
        return title;
    };
    if theme.is_empty() || theme.split_whitespace().any(|word| matches!(word,
        "cover" | "remix" | "live" | "instrumental" | "karaoke" | "acoustic"
        | "edit" | "version" | "size" | "slowed" | "sped" | "extended" | "short"
        | "demo" | "reverb" | "remaster" | "nightcore" | "clean" | "censored"))
    {
        return title;
    }
    let base = base.trim_end();
    let lower = base.to_ascii_lowercase();
    if lower.ends_with("(official music video)") || lower.ends_with("(official audio)") {
        return base;
    }
    title
}

fn title_matches(expected: &str, actual: &str) -> bool {
    equivalent(expected, actual)
        || (without_guest_credit(expected).is_none()
            && without_guest_credit(actual).is_some_and(|base| equivalent(expected, base)))
}

fn split_credit(value: &str) -> Option<(&str, &str)> {
    let separators = [" - ", " – ", " — "];
    let (artist, title) = separators
        .iter()
        .find_map(|separator| value.split_once(*separator))?;
    let artist = artist.trim();
    let title = title.trim();
    if artist.is_empty()
        || title.is_empty()
        || separators
            .iter()
            .any(|separator| artist.contains(*separator) || title.contains(*separator))
    {
        return None;
    }
    Some((artist, title))
}

fn channel_name(value: &str) -> &str {
    let value = value.trim();
    for suffix in [" - topic", " – topic", " — topic"] {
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

fn display_title(mut title: &str) -> &str {
    title = title.trim();
    loop {
        let open = match title.chars().last() {
            Some(')') => '(',
            Some(']') => '[',
            _ => return title,
        };
        let Some((prefix, suffix)) = title.rsplit_once(open) else {
            return title;
        };
        let label = normalize(suffix, true);
        if !matches!(
            label.as_str(),
            "album version"
                | "original mix"
                | "soundtrack version"
                | "official music video"
                | "music video"
                | "official video"
                | "official audio"
                | "lyric video"
                | "lyrics"
                | "official visualizer"
                | "visualizer"
                | "mv"
        ) {
            return title;
        }
        title = prefix.trim_end();
    }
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
        && artist_matches(artist, candidate_artist)
        && title_matches(display_title(title), display_title(candidate_title))
}

/// Compare a selected catalog track with an external audio candidate.
pub fn matches_track(
    artist: &str,
    title: &str,
    duration_ms: u64,
    candidate: &ExternalTrack,
) -> bool {
    if !candidate.provider.valid_id(&candidate.external_id)
        || !candidate
            .duration_ms
            .is_some_and(|actual| duration_matches(duration_ms, actual))
    {
        return false;
    }
    let target_title = display_title(title);
    let candidate_title = display_title(if candidate.provider == MusicProvider::Youtube {
        theme_video_title(&candidate.title)
    } else {
        &candidate.title
    });
    let channel = channel_name(candidate.channel.as_deref().unwrap_or_default());
    if title_matches(target_title, candidate_title) {
        let credited = primary_credit(artist).is_none()
            && candidate
                .artists
                .iter()
                .any(|credit| equivalent(artist, credit));
        if artist_matches(artist, channel) || credited {
            return true;
        }
        if candidate.provider == MusicProvider::Youtube {
            let lower = channel.to_lowercase();
            if let Some(prefix) = lower.strip_suffix("vevo") {
                let left = normalize(artist, true).replace(' ', "");
                if !left.is_empty() && left == normalize(prefix, true).replace(' ', "") {
                    return true;
                }
            }
        }
    }
    matches!(
        candidate.provider,
        MusicProvider::Youtube | MusicProvider::Soundcloud
    ) && split_credit(candidate_title).is_some_and(|(credit, name)| {
        artist_matches(artist, credit) && title_matches(target_title, name)
    })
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
    if candidate.provider != MusicProvider::Youtube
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
    if split_credit(upload).is_some_and(|(left, right)| {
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
    fn official_anime_theme_video_matches_without_dropping_version_evidence() {
        let title = "Creepy Nuts - Mirage (Official Music Video) [OP Theme to Call of the Night Season 2]";
        assert!(matches_track("Creepy Nuts", "Mirage", 140_000,
            &video(title, "Creepy Nuts", 141_000)));
        for title in [
            "Creepy Nuts - Mirage (Cover) (Official Music Video) [OP Theme to Call of the Night Season 2]",
            "Creepy Nuts - Mirage (Official Music Video) [OP Theme to Call of the Night Season 2 TV Size]",
            "Other - Mirage (Official Music Video) [OP Theme to Call of the Night Season 2]",
            "Creepy Nuts - Mirage [OP Theme to Call of the Night Season 2]",
        ] {
            assert!(!matches_track("Creepy Nuts", "Mirage", 140_000,
                &video(title, "Creepy Nuts", 141_000)));
        }
        assert!(!matches_track("Creepy Nuts", "Mirage", 140_000,
            &video(title, "Creepy Nuts", 150_000)));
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
