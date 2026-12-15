//! Conservative presentation parsing. Never infer an artist from duration alone.
use super::{artist_matches, equivalent, normalize, title_matches};
use crate::{ExternalTrack, MusicProvider};

fn version_alias(value: &str) -> Option<(&str, &'static str)> {
    let value = value.trim();
    let value = [".mp3", ".m4a", ".flac", ".wav"]
        .into_iter()
        .find_map(|suffix| value.strip_suffix(suffix))
        .unwrap_or(value);
    let (base, suffix) = if let Some(value) = value.strip_suffix(')') {
        value.rsplit_once('(')?
    } else if let Some(value) = value.strip_suffix(']') {
        value.rsplit_once('[')?
    } else if let Some(value) = value.strip_suffix('）') {
        value.rsplit_once('（')?
    } else {
        value.rsplit_once(" - ")?
    };
    let kind = match normalize(suffix, true).as_str() {
        "instrumental"
        | "instrumental version"
        | "instrumental ver"
        | "inst"
        | "off vocal"
        | "off vocal ver"
        | "off vocal version"
        | "インスト" => "instrumental",
        "live" | "live version" | "live ver" => "live",
        "acoustic" | "acoustic version" | "acoustic ver" | "unplugged" => "acoustic",
        "tv size" | "tv edit" | "tvサイズ" => "tv size",
        "karaoke" | "カラオケ" => "karaoke",
        _ => return None,
    };
    Some((base.trim(), kind))
}

pub(super) fn version_alias_matches(expected: &str, actual: &str) -> bool {
    match (version_alias(expected), version_alias(actual)) {
        (Some((left, left_kind)), Some((right, right_kind))) => {
            left_kind == right_kind && equivalent(left, right)
        }
        _ => false,
    }
}

fn presentation_suffix(value: &str) -> bool {
    let suffix = normalize(value, false);
    if matches!(
        suffix.as_str(),
        "" | "mv"
            | "music video"
            | "official music video"
            | "official audio"
            | "lyric video"
            | "lyrics"
            | "official lyric video"
            | "music clip"
            | "official music clip"
            | "official amv"
            | "collaboration movie"
    ) {
        return true;
    }
    if suffix.starts_with("tv anime ")
        && suffix.ends_with("collaboration movie")
        && !super::versions::has_alternate_marker(&suffix)
    {
        return true;
    }
    // Only explicit video labels followed by a theme credit. Do not remove
    // arbitrary subtitles or alternate recording markers.
    let theme = [
        "mv ",
        "music video ",
        "official music video ",
        "music clip ",
    ]
    .into_iter()
    .find_map(|prefix| suffix.strip_prefix(prefix));
    theme.is_some_and(|theme| {
        (theme.starts_with("tv anime ")
            || theme.starts_with("tvアニメ")
            || theme.starts_with("アニメ")
            || theme.ends_with("オープニングテーマ")
            || theme.ends_with("エンディングテーマ"))
            && (theme.ends_with("ending theme song")
                || theme.ends_with("opening theme song")
                || theme.ends_with("edテーマ")
                || theme.ends_with("opテーマ")
                || theme.ends_with("オープニングテーマ")
                || theme.ends_with("エンディングテーマ"))
            && !theme.split_whitespace().any(|word| {
                matches!(
                    word,
                    "cover"
                        | "remix"
                        | "live"
                        | "reaction"
                        | "instrumental"
                        | "karaoke"
                        | "size"
                        | "edit"
                        | "version"
                )
            })
    })
}

fn explicit_artist(expected: &str, credit: &str) -> bool {
    if artist_matches(expected, credit) {
        return true;
    }
    // A vocalist after a colon is only accepted after an exact artist prefix.
    credit.split_once(':').is_some_and(|(main, guest)| {
        equivalent(expected, main)
            && !normalize(guest, false).is_empty()
            && !crate::source_assessment::has_alternate_marker(guest)
    })
}

fn quoted_match(artist: &str, title: &str, candidate: &ExternalTrack) -> bool {
    let name = candidate.title.trim();
    // Leading Japanese series label, e.g. 【リゼロ】, is not the artist.
    let name = name
        .strip_prefix('【')
        .and_then(|value| value.split_once('】'))
        .filter(|(label, _)| !crate::source_assessment::has_alternate_marker(label))
        .map(|(_, rest)| rest.trim())
        .unwrap_or(name);
    for (open, close) in [('「', '」'), ('『', '』'), ('“', '”'), ('"', '"')] {
        let Some((credit, rest)) = name.split_once(open) else {
            continue;
        };
        let Some((track, suffix)) = rest.split_once(close) else {
            continue;
        };
        if explicit_artist(artist, credit.trim())
            && title_matches(title, track.trim())
            && presentation_suffix(suffix)
        {
            return true;
        }
    }
    false
}

fn title_first_credit(artist: &str, title: &str, candidate: &ExternalTrack) -> bool {
    let mut parts = candidate.title.split(" | ");
    let (Some(name), Some(credit), Some(suffix)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    parts.next().is_none()
        && title_matches(title, name)
        && explicit_artist(artist, credit)
        && normalize(suffix, false).ends_with("ending song lyric video")
        && !normalize(suffix, false).split_whitespace().any(|word| {
            matches!(
                word,
                "cover"
                    | "remix"
                    | "live"
                    | "reaction"
                    | "instrumental"
                    | "karaoke"
                    | "size"
                    | "edit"
                    | "version"
            )
        })
}

pub(super) fn matches(artist: &str, title: &str, candidate: &ExternalTrack) -> bool {
    candidate.provider == MusicProvider::Youtube
        && (quoted_match(artist, title, candidate)
            || title_first_credit(artist, title, candidate)
            || super::presentation::matches(artist, title, candidate))
}

#[cfg(test)]
mod tests {
    use crate::{matching::matches_track, ExternalTrack, MusicProvider};

    fn video(name: &str, channel: &str, duration: u64) -> ExternalTrack {
        ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "abcdefghijk".into(),
            title: name.into(),
            channel: Some(channel.into()),
            artists: Vec::new(),
            duration_ms: Some(duration),
        }
    }

    #[test]
    fn captured_search_regressions() {
        for (artist, title, duration, name, channel, actual, expected) in [
            ("Myth & Roid", "Ender Ember", 241_000, "Ender Ember", "MYTH & ROID feat. TK (凛として時雨)", 242_000, true),
            ("Myth & Roid", "Ender Ember", 241_000, "MYTH & ROID feat. TK(凛として時雨)「Ender Ember」MV（TVアニメ「Re:ゼロから始める異世界生活 4th season」EDテーマ）", "MYTH & ROID Official Channel and 2 more", 243_000, true),
            ("Myth & Roid", "Ender Ember", 241_000, "【リゼロ】MYTH & ROID feat. TK (凛として時雨)「Ender Ember」-lyric video-", "Re:Zero", 238_000, true),
            ("TK from Ling tosite sigure", "UN-APEX", 260_000, "TK from Ling tosite sigure 『UN-APEX』 Music Video（TV Anime「Solo Leveling Season 2」 Ending Theme Song)", "凛として時雨 / TK", 264_000, true),
            ("TK from Ling tosite sigure", "UN-APEX", 260_000, "UN-APEX | TK from Ling tosite sigure | Solo Leveling Ending Song - Lyric Video", "Milan Records USA", 261_000, true),
            ("SawanoHiroyuki[nZk]", "INERTIA", 199_000, "SawanoHiroyuki[nZk]:Rei \"INERTIA\" Music Video", "澤野弘之 / SawanoHiroyuki[nZk]", 200_000, true),
            ("SawanoHiroyuki[nZk]", "INERTIA", 199_000, "SawanoHiroyuki[nZk]:Rei『INERTIA（Studio Live Version）』", "澤野弘之 / SawanoHiroyuki[nZk]", 204_000, false),
            ("Mori Calliope", "LET'S JUST CRASH", 195_000, "LET'S JUST CRASH | Mori Calliope · syudou | UNCUT ROCK!! 3D Birthday Live", "Arashi Radio", 195_000, false),
            ("Ado", "MAGIC", 172_000, "Ado - MAGIC (Kasane Teto Cover)", "Daminrou", 173_000, false),
            ("ZUTOMAYO", "TAIDADA", 226_000, "「TAIDADA」(2024.10.4 Digital Release) | TVアニメ「ダンダダン」エンディングテーマ", "MBS Animation 公式チャンネル", 227_000, false),
            ("Mori Calliope", "Go-Getters", 195_000, "Mori Calliope - Go-Getters | Suicide Squad Isekai ED (Cover by Shiro Neko)", "Shiro Neko", 197_000, false),
        ] {
            assert_eq!(matches_track(artist, title, duration, &video(name, channel, actual)), expected, "{name}");
        }
    }

    #[test]
    fn nested_guest_credit_does_not_remove_other_suffixes() {
        for name in [
            "Ender Ember (feat. TK (凛として時雨))",
            "Ender Ember [feat. TK (凛として時雨)]",
        ] {
            assert!(matches_track(
                "Myth & Roid",
                "Ender Ember",
                241_000,
                &video(name, "MYTH & ROID", 241_000)
            ));
        }
        for name in [
            "Ender Ember (feat. TK) (Piano)",
            "Ender Ember (feat. TK (Off Vocal))",
            "Ender Ember (feat. TK (Live))",
        ] {
            assert!(!matches_track(
                "Myth & Roid",
                "Ender Ember",
                241_000,
                &video(name, "MYTH & ROID", 241_000)
            ));
        }
    }

    #[test]
    fn requested_version_is_not_a_global_exclusion() {
        let instrumental = video("Song (Off Vocal)", "Artist", 180_000);
        assert!(matches_track(
            "Artist",
            "Song (Instrumental)",
            180_000,
            &instrumental
        ));
        assert!(!matches_track("Artist", "Song", 180_000, &instrumental));
        assert!(!matches_track(
            "Artist",
            "Song (Karaoke)",
            180_000,
            &instrumental
        ));
        assert!(!matches_track(
            "Artist",
            "Song (Instrumental)",
            180_000,
            &video("Song", "Artist", 180_000)
        ));
        assert!(matches_track(
            "Earth, Wind & Fire",
            "Song",
            180_000,
            &video("Song", "Earth, Wind & Fire feat. Guest", 180_000)
        ));
        assert!(!matches_track(
            "MYTH & ROID",
            "Song",
            180_000,
            &video("Song", "MYTH & Other", 180_000)
        ));
    }
}
