//! Conservative comparison of server-observed, primary-artist release evidence.
use std::collections::HashSet;

#[derive(Clone)]
pub(crate) struct Track {
    pub title: String,
    pub position: (u16, u16),
    pub duration_ms: u64,
    pub credits: Vec<String>,
    pub isrc: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Release {
    pub title: String,
    pub kind: String,
    pub date: Option<String>,
    pub standard_id: Option<String>,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Evidence {
    MultipleReleases,
    StandardIdentifiers,
}

fn key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn date_matches(a: &str, b: &str) -> bool {
    fn valid(date: &str) -> bool {
        let pieces: Vec<_> = date.split('-').collect();
        let field = |index: usize, len, min, max| {
            pieces.get(index).is_some_and(|part| {
                part.len() == len
                    && part.bytes().all(|byte| byte.is_ascii_digit())
                    && part.parse::<u16>().is_ok_and(|n| (min..=max).contains(&n))
            })
        };
        pieces.len() <= 3
            && field(0, 4, 1000, 2999)
            && (pieces.len() < 2 || field(1, 2, 1, 12))
            && (pieces.len() < 3 || field(2, 2, 1, 31))
    }
    valid(a) && valid(b) && a.get(..a.len().min(b.len())) == b.get(..a.len().min(b.len()))
}

fn valid_isrc(raw: &str) -> bool {
    let s = raw.as_bytes();
    s.len() == 12
        && s[..2].iter().all(u8::is_ascii_uppercase)
        && s[2..5].iter().all(u8::is_ascii_alphanumeric)
        && s[5..].iter().all(u8::is_ascii_digit)
}

fn gtin(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    if !matches!(bytes.len(), 8 | 12..=14) || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let sum: usize = bytes
        .iter()
        .rev()
        .enumerate()
        .map(|(index, digit)| usize::from(digit - b'0') * if index % 2 == 0 { 1 } else { 3 })
        .sum();
    (sum.is_multiple_of(10) && bytes.iter().any(|digit| *digit != b'0'))
        .then(|| raw.trim_start_matches('0'))
}

pub(crate) fn release_label(title: &str) -> String {
    key(title)
}

fn title(release: &Release) -> String {
    release_label(&release.title)
}

fn signature(a: &Release, b: &Release) -> Option<bool> {
    let label = title(a);
    if label.is_empty()
        || label != title(b)
        || a.kind != b.kind
        || !matches!(a.kind.as_str(), "album" | "ep" | "single")
        || !a
            .date
            .as_deref()
            .zip(b.date.as_deref())
            .is_some_and(|(x, y)| date_matches(x, y))
        || a.tracks.is_empty()
        || a.tracks.len() != b.tracks.len()
        || a.tracks.len() > 100
    {
        return None;
    }
    let mut codes = HashSet::new();
    let mut previous = (0, 0);
    for (x, y) in a.tracks.iter().zip(&b.tracks) {
        if x.position <= previous
            || x.position != y.position
            || x.position.0 == 0
            || x.position.1 == 0
            || x.duration_ms == 0
            || y.duration_ms == 0
            || x.duration_ms.abs_diff(y.duration_ms) > 2500
            || key(&x.title).is_empty()
            || key(&x.title) != key(&y.title)
            || x.credits.is_empty()
            || x.credits
                .iter()
                .map(|s| key(s))
                .ne(y.credits.iter().map(|s| key(s)))
        {
            return None;
        }
        previous = x.position;
        if let Some((c, d)) = x
            .isrc
            .as_deref()
            .filter(|s| valid_isrc(s))
            .zip(y.isrc.as_deref().filter(|s| valid_isrc(s)))
        {
            if c != d {
                return None;
            }
            codes.insert(c);
        }
    }
    let both_standard_ids = a
        .standard_id
        .as_deref()
        .and_then(gtin)
        .zip(b.standard_id.as_deref().and_then(gtin));
    if both_standard_ids.is_some_and(|(x, y)| x != y) {
        return None;
    }
    Some(both_standard_ids.is_some() && codes.len() >= 2)
}

pub(crate) fn same_edition(a: &Release, b: &Release) -> bool {
    signature(a, b).is_some()
}

/// Caller selects only releases with a verified primary artist. This function
/// carries no artist/profile identity across the provider boundary on its own.
pub(crate) fn compare(a: &[Release], b: &[Release]) -> Option<Evidence> {
    let mut independent = Vec::<HashSet<String>>::new();
    let mut strong = false;
    for left in a {
        let label = title(left);
        // Multiple issues of the same title are not distinct evidence. A
        // version that cannot be unambiguously paired is skipped altogether.
        if a.iter().filter(|release| title(release) == label).count() != 1
            || b.iter().filter(|release| title(release) == label).count() != 1
        {
            continue;
        }
        let Some(right) = b.iter().find(|release| title(release) == label) else {
            continue;
        };
        if let Some(exact_codes) = signature(left, right) {
            let recordings: HashSet<_> =
                left.tracks.iter().map(|track| key(&track.title)).collect();
            if independent
                .iter()
                .all(|votes| votes.is_disjoint(&recordings))
            {
                independent.push(recordings);
            }
            strong |= exact_codes;
        }
    }
    if strong {
        Some(Evidence::StandardIdentifiers)
    } else if independent.len() >= 2 {
        Some(Evidence::MultipleReleases)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
