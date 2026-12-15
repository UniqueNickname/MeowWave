//! Hard version compatibility gate shared by every identity path.
use super::{equivalent, normalize};

pub(crate) fn markers(value: &str) -> Vec<&'static str> {
    let value = normalize(value, false);
    let words: Vec<_> = value.split_whitespace().collect();
    let mut result = Vec::new();
    for (kind, aliases) in [
        (
            "instrumental",
            &[
                "instrumental",
                "inst",
                "off vocal",
                "インスト",
                "オフボーカル",
                "ボーカルなし",
                "歌なし",
            ][..],
        ),
        ("karaoke", &["karaoke", "カラオケ", "ニコカラ"][..]),
        ("live", &["live", "concert", "ライブ", "birthday live"][..]),
        ("cover", &["cover", "歌ってみた", "カバー"][..]),
        ("remix", &["remix", "bootleg", "ремикс", "リミックス"][..]),
        (
            "piano",
            &[
                "piano version",
                "piano cover",
                "piano arrangement",
                "piano",
                "ピアノ",
                "lofi piano",
            ][..],
        ),
        (
            "orchestra",
            &["orchestra", "orchestral", "オーケストラ"][..],
        ),
        ("lofi", &["lofi", "lo fi"][..]),
        ("key_change", &["key change", "semitone", "キー変更"][..]),
        ("acoustic", &["acoustic", "unplugged"][..]),
        (
            "short",
            &[
                "tv size",
                "tv edit",
                "short version",
                "short ver",
                "anime edit",
                "tvサイズ",
            ][..],
        ),
        ("speed", &["sped up", "nightcore"][..]),
        ("slowed", &["slowed", "reverb"][..]),
        ("remaster", &["remaster", "remastered"][..]),
        ("demo", &["demo"][..]),
        ("edit", &["radio edit", "extended", "extended version"][..]),
        ("english", &["english version", "english ver"][..]),
        ("japanese", &["japanese version", "japanese ver"][..]),
        ("clean", &["clean", "censored"][..]),
        ("explicit", &["explicit", "uncensored"][..]),
        (
            "non_music",
            &["reaction", "tribute", "mashup", "review", "fan edit"][..],
        ),
    ] {
        if aliases.iter().any(|&alias| {
            let parts: Vec<_> = alias.split_whitespace().collect();
            words
                .windows(parts.len())
                .any(|window| window == parts.as_slice())
                || (!alias.is_ascii() && value.contains(alias))
        }) {
            result.push(kind);
        }
    }
    if !result.contains(&"key_change")
        && words.iter().any(|word| {
            word.strip_suffix("key").is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            })
        })
    {
        result.push("key_change");
    }
    result.sort_unstable();
    result
}

pub(crate) fn has_alternate_marker(value: &str) -> bool {
    !markers(value).is_empty()
}

pub(crate) fn compatible(expected: &str, actual: &str) -> bool {
    // Exact titles may legitimately contain words such as Live or Cover.
    if equivalent(expected, actual) {
        return true;
    }
    let expected = markers(expected);
    let actual = markers(actual);
    expected == actual && !actual.contains(&"non_music")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_gate_precedes_credit_and_presentation_parsing() {
        assert!(!compatible(
            "Recollect",
            "Recollect - Konomi Suzuki feat. Ashnikko [Chronomesis Remix]"
        ));
        assert!(!compatible("Song", "Song (Anime Edit)"));
        assert!(!compatible("Song", "Song +1Key"));
        assert!(compatible("Song (Instrumental)", "Song (Off Vocal)"));
        assert!(compatible("Live", "Live"));
        assert!(!compatible("Song (Instrumental)", "Song (Karaoke)"));
    }
}
