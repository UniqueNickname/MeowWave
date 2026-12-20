//! Recording title and presentation labels; version policy is independent.
use super::{equivalent, normalize, recording_credit, versions};

// Strip an explicit guest credit only at the end of a title. Keep all version
// labels; an extra remix/live/cover marker must not disappear with the credit.
fn without_guest_credit(title: &str) -> Option<&str> {
    let (open, close) = match title.chars().last()? {
        ')' => ('(', ')'),
        ']' => ('[', ']'),
        '）' => ('（', '）'),
        _ => return None,
    };
    let mut depth = 0;
    let index = title.char_indices().rev().find_map(|(index, ch)| {
        if ch == close {
            depth += 1;
        } else if ch == open {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
        None
    })?;
    let credit = normalize(&title[index + open.len_utf8()..], false);
    let mut words = credit.split_whitespace();
    if !matches!(words.next(), Some("feat" | "ft" | "featuring"))
        || words.clone().next().is_none()
        || versions::has_alternate_marker(&credit)
        || words.any(|word| {
            matches!(
                word,
                "edit" | "version" | "mix" | "size" | "piano" | "extended"
            )
        })
    {
        return None;
    }
    Some(title[..index].trim_end())
}

pub(crate) fn title_matches(expected: &str, actual: &str) -> bool {
    equivalent(expected, actual)
        || compact_title_matches(expected, actual)
        || recording_credit::version_alias_matches(expected, actual)
        || (without_guest_credit(expected).is_none()
            && without_guest_credit(actual).is_some_and(|base| equivalent(expected, base)))
}

pub(crate) fn display_title(mut title: &str) -> &str {
    title = title.trim();
    loop {
        let open = match title.chars().last() {
            Some(')') => '(',
            Some(']') => '[',
            Some('）') => '（',
            _ => return title,
        };
        let Some((prefix, suffix)) = title.rsplit_once(open) else {
            return title;
        };
        // A copyright notice in a catalog title is not an edition marker.
        // Keep it in displayed metadata and strip only these exact bracketed labels.
        let label = normalize(suffix, true);
        if !matches!(
            label.as_str(),
            "album version"
                | "original mix"
                | "soundtrack version"
                | "official music video"
                | "music video"
                | "official video"
                | "music clip"
                | "official music clip"
                | "official amv"
                | "collaboration movie"
                | "official audio"
                | "lyric video"
                | "lyrics"
                | "official visualizer"
                | "visualizer"
                | "mv"
                | "cc by"
                | "cc by 40"
        ) {
            return title;
        }
        title = prefix.trim_end();
    }
}

fn compact_title_matches(expected: &str, actual: &str) -> bool {
    let left = normalize(expected, true);
    let right = normalize(actual, true);
    // Allow letter-joined spelling only for complete Latin title matches.
    !left.is_empty()
        && left.is_ascii()
        && right.is_ascii()
        && (left.contains(' ') || right.contains(' '))
        && left.replace(' ', "") == right.replace(' ', "")
}
