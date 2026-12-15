use super::normalize;

// A trailing anime/theme credit is presentation metadata only when a video
// explicitly identifies itself as an official music video or audio upload.
// Never strip arbitrary subtitles, version markers or standalone TV-size tags.
pub(super) fn theme_video_title(title: &str) -> &str {
    let title = title.trim();
    let Some((base, label)) = title
        .strip_suffix(']')
        .and_then(|value| value.rsplit_once('['))
    else {
        return title;
    };
    let label = normalize(label, false);
    let japanese_theme = (label.starts_with("tvアニメ") || label.starts_with("アニメ"))
        && (label.ends_with("edテーマ")
            || label.ends_with("opテーマ")
            || label.ends_with("オープニングテーマ")
            || label.ends_with("エンディングテーマ"));
    let Some(theme) = label
        .strip_prefix("op theme to ")
        .or_else(|| label.strip_prefix("ed theme to "))
        .or_else(|| label.strip_prefix("opening theme to "))
        .or_else(|| label.strip_prefix("ending theme to "))
        .or_else(|| japanese_theme.then_some(label.as_str()))
    else {
        return title;
    };
    if theme.is_empty()
        || theme.split_whitespace().any(|word| {
            matches!(
                word,
                "cover"
                    | "remix"
                    | "live"
                    | "instrumental"
                    | "karaoke"
                    | "acoustic"
                    | "edit"
                    | "version"
                    | "size"
                    | "slowed"
                    | "sped"
                    | "extended"
                    | "short"
                    | "demo"
                    | "reverb"
                    | "remaster"
                    | "nightcore"
                    | "clean"
                    | "censored"
            )
        })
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

// Some label uploads use Artist ”Title” Music Video Ending Theme for the
// TV anime ... instead of Artist - Title (Official Music Video) [ED ...].
pub(super) fn quoted_theme_credit(title: &str) -> Option<(&str, &str)> {
    let title = title.trim();
    for (open, close) in [('“', '”'), ('”', '”'), ('"', '"'), ('「', '」')] {
        let Some((artist, rest)) = title.split_once(open) else {
            continue;
        };
        let Some((name, suffix)) = rest.split_once(close) else {
            continue;
        };
        let suffix = normalize(suffix, false);
        let theme = [
            "music video ending theme for the tv anime ",
            "music video opening theme for the tv anime ",
            "official music video ending theme for the tv anime ",
            "official music video opening theme for the tv anime ",
        ]
        .into_iter()
        .find_map(|prefix| suffix.strip_prefix(prefix));
        let Some(theme) = theme else {
            continue;
        };
        if theme.is_empty()
            || theme.split_whitespace().any(|word| {
                matches!(
                    word,
                    "cover"
                        | "remix"
                        | "live"
                        | "instrumental"
                        | "karaoke"
                        | "acoustic"
                        | "edit"
                        | "version"
                        | "size"
                        | "slowed"
                        | "sped"
                        | "extended"
                        | "short"
                        | "demo"
                        | "reverb"
                        | "remaster"
                        | "nightcore"
                        | "clean"
                        | "censored"
                )
            })
        {
            continue;
        }
        let (artist, name) = (artist.trim(), name.trim());
        if !artist.is_empty() && !name.is_empty() {
            return Some((artist, name));
        }
    }
    None
}
