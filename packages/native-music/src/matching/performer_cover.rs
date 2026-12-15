//! Recognize a cover performed by the requested artist, not another vocalist.
use super::{channel_name, equivalent, normalize, versions};
use crate::{ExternalTrack, MusicProvider};
use unicode_normalization::UnicodeNormalization;

pub(super) fn matches(artist: &str, title: &str, candidate: &ExternalTrack) -> bool {
    if candidate.provider != MusicProvider::Youtube
        || !candidate.provider.valid_id(&candidate.external_id)
        || !versions::markers(title).is_empty()
        || versions::markers(&candidate.title) != ["cover"]
        || !equivalent(
            artist,
            channel_name(candidate.channel.as_deref().unwrap_or_default()),
        )
        || candidate
            .artists
            .iter()
            .any(|credit| !equivalent(artist, credit))
    {
        return false;
    }

    let artist_key = normalize(artist, false);
    if artist_key.is_empty() {
        return false;
    }
    let raw: String = candidate.title.nfkc().collect();
    let raw = raw.trim();
    let raw = raw
        .strip_prefix('【')
        .and_then(|value| value.split_once('】'))
        .filter(|(label, _)| {
            matches!(
                normalize(label, false).as_str(),
                "mv" | "music video" | "official music video" | "official audio"
            )
        })
        .map_or(raw, |(_, rest)| rest.trim());
    // Require the cover label on the performer credit, not an arbitrary
    // suffix on the song. Both the explicit credit and channel must agree.
    ["/", " - ", " – ", " — ", " | "]
        .into_iter()
        .any(|separator| {
            raw.split_once(separator).is_some_and(|(name, credit)| {
                equivalent(title, name)
                    && ["cover", "歌ってみた", "カバー"]
                        .iter()
                        .any(|label| normalize(credit, false) == format!("{artist_key} {label}"))
            })
        })
}

#[cfg(test)]
mod tests {
    use crate::{matching, source_assessment, ExternalTrack, MusicProvider};

    #[test]
    fn performer_cover_requires_explicit_credit_channel_and_duration() {
        let mut candidate = ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "XPLkkdMFmco".into(),
            title: "【MV】propose / 9Lana cover".into(),
            channel: Some("9Lana".into()),
            artists: Vec::new(),
            duration_ms: Some(234_000),
        };
        let matched = |candidate: &ExternalTrack| {
            matching::matches_track("9Lana", "propose", 234_000, candidate)
        };
        assert!(matched(&candidate));
        let assessment = source_assessment::assess("9Lana", "propose", 234_000, &candidate);
        assert_eq!(assessment.confidence, "high");
        candidate.duration_ms = Some(228_000);
        assert!(!matched(&candidate));
        candidate.duration_ms = Some(234_000);
        assert!(!matching::matches_identity(
            "9Lana",
            "propose (Live)",
            &candidate
        ));
        candidate.channel = Some("Other".into());
        assert!(!matched(&candidate));
        candidate.channel = Some("9Lana".into());
        candidate.artists = vec!["Other".into()];
        assert!(!matched(&candidate));
        candidate.artists.clear();
        for name in [
            "【MV】propose / Other cover",
            "【MV】propose / 9Lana cover remix",
            "【MV】propose / 9Lana cover off vocal",
            "【MV】propose / 9Lana karaoke cover",
            "【MV】propose / 9Lana cover piano",
            "【MV】different / 9Lana cover",
            "【MV】propose (cover) / 9Lana",
        ] {
            candidate.title = name.into();
            assert!(!matched(&candidate), "{name}");
        }
        candidate.title = "Song / Artist (Cover)".into();
        candidate.channel = Some("Artist".into());
        assert!(matching::matches_identity("Artist", "Song", &candidate));
        candidate.provider = MusicProvider::Soundcloud;
        candidate.external_id = "123".into();
        assert!(!matching::matches_identity("Artist", "Song", &candidate));
    }
}
