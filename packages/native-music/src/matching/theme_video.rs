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
    let Some(theme) = label
        .strip_prefix("op theme to ")
        .or_else(|| label.strip_prefix("ed theme to "))
        .or_else(|| label.strip_prefix("opening theme to "))
        .or_else(|| label.strip_prefix("ending theme to "))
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
