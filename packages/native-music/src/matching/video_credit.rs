//! Explicit title-first music-video credits, without changing duration policy.
use super::{artist_matches, channel_name, equivalent, normalize};
use crate::ExternalTrack;

fn title_with_guest(expected: &str, title: &str) -> bool {
    if super::title_matches(expected, title) {
        return true;
    }
    let lower = title.to_ascii_lowercase();
    let Some((index, separator)) = [" feat. ", " feat ", " ft. ", " ft ", " featuring "]
        .into_iter()
        .filter_map(|separator| lower.find(separator).map(|index| (index, separator)))
        .min_by_key(|(index, _)| *index)
    else {
        return false;
    };
    let base = title[..index].trim();
    let guest = &title[index + separator.len()..];
    let guest = normalize(guest, false);
    equivalent(expected, base)
        && !guest.is_empty()
        && !guest.split_whitespace().any(|word| {
            matches!(
                word,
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
                    | "remastered"
                    | "clean"
                    | "censored"
                    | "nightcore"
                    | "extended"
                    | "version"
                    | "mix"
                    | "tv"
                    | "size"
                    | "short"
                    | "reaction"
                    | "tribute"
            )
        })
}

/// Accept "Track feat. Guest / Music Video | Main Artist" only when
/// both the explicit artist credit and the channel support the main artist.
/// The enclosing matcher still requires the original duration tolerance.
pub(super) fn matches(artist: &str, title: &str, candidate: &ExternalTrack) -> bool {
    let Some((left, credit)) = candidate.title.rsplit_once(" | ") else {
        return false;
    };
    let Some((name, label)) = left.rsplit_once(" / ") else {
        return false;
    };
    if !matches!(
        normalize(label, false).as_str(),
        "music video" | "official music video" | "official video" | "official audio" | "mv"
    ) {
        return false;
    }
    artist_matches(artist, credit.trim())
        && artist_matches(
            artist,
            channel_name(candidate.channel.as_deref().unwrap_or_default()),
        )
        && title_with_guest(title, name.trim())
}

#[cfg(test)]
mod tests {
    use crate::{matching::matches_track, ExternalTrack, MusicProvider};

    fn video(title: &str, channel: &str, duration: u64) -> ExternalTrack {
        ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "1ielcYtPpnE".into(),
            title: title.into(),
            channel: Some(channel.into()),
            artists: Vec::new(),
            duration_ms: Some(duration),
        }
    }

    #[test]
    fn title_first_official_video_is_recognized_but_length_still_matters() {
        let artist = "Survive Said The Prophet";
        let title = "Speak of the Devil";
        let name = "Speak of the Devil feat. Masato / Music Video | Survive Said The Prophet";
        // Synthetic clip duration: the real video's duration is not assumed.
        let candidate = video(name, artist, 236_000);
        assert!(matches_track(artist, title, 236_000, &candidate));
        assert!(!matches_track(artist, title, 222_000, &candidate));
        // Manual duration review deliberately tests identity with catalog
        // duration substituted; the original observation remains unchanged.
        let mut identity = candidate.clone();
        identity.duration_ms = Some(222_000);
        assert!(matches_track(artist, title, 222_000, &identity));
        assert_eq!(candidate.duration_ms, Some(236_000));
        assert!(matches_track(
            artist,
            title,
            222_000,
            &video(
                "Speak of the Devil / Official Music Video | Survive Said The Prophet",
                artist,
                222_000
            )
        ));
    }

    #[test]
    fn explicit_video_credit_does_not_accept_other_versions_or_artists() {
        let artist = "Survive Said The Prophet";
        for title in [
            "Speak of the Devil feat. Masato Remix / Music Video | Survive Said The Prophet",
            "Speak of the Devil feat. Masato (Live) / Music Video | Survive Said The Prophet",
            "Speak of the Devil (Cover) feat. Masato / Music Video | Survive Said The Prophet",
            "Speak of the Devil feat. Masato / Music Video | Other",
            "Speak of the Devil feat. Masato / Fan Cover | Survive Said The Prophet",
            "Other Song feat. Masato / Music Video | Survive Said The Prophet",
        ] {
            assert!(!matches_track(
                artist,
                "Speak of the Devil",
                222_000,
                &video(title, artist, 222_000)
            ));
        }
        let title = "Speak of the Devil feat. Masato / Music Video | Survive Said The Prophet";
        assert!(!matches_track(
            artist,
            "Speak of the Devil",
            222_000,
            &video(title, "Unrelated channel", 222_000)
        ));
    }
}
