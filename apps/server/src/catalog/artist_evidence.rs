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
    ParallelEditions,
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

// Distributor display formats may append a guest credit to the track title.
// Strip only the recognized terminal credit, never a version suffix.
fn recording_label(title: &str) -> String {
    let title = key(title);
    for marker in [" (feat. ", " (ft. ", " [feat. ", " [ft. "] {
        if let Some((name, tail)) = title.rsplit_once(marker) {
            let closing = if marker.contains('(') { ')' } else { ']' };
            if let Some(credits) = tail.strip_suffix(closing) {
                if !name.is_empty()
                    && !credits.is_empty()
                    && !credits.contains(['(', ')', '[', ']'])
                {
                    return name.to_owned();
                }
            }
        }
    }
    title
}

fn close_dates(a: &str, b: &str) -> bool {
    let parse =
        |raw| time::Date::parse(raw, &time::format_description::well_known::Iso8601::DATE).ok();
    date_matches(a, b)
        || parse(a)
            .zip(parse(b))
            .is_some_and(|(a, b)| (a - b).whole_days().abs() <= 1)
}

fn comparable_editions(a: &Release, b: &Release) -> Option<bool> {
    if title(a).is_empty()
        || title(a) != title(b)
        || (a.kind != b.kind && a.kind != "unknown" && b.kind != "unknown")
        || !a
            .date
            .as_deref()
            .zip(b.date.as_deref())
            .is_some_and(|(a, b)| close_dates(a, b))
        || a.tracks.len() != b.tracks.len()
        || !(5..=100).contains(&a.tracks.len())
    {
        return None;
    }
    let mut near = 0;
    let mut previous = (0, 0);
    let mut titles = HashSet::new();
    for (x, y) in a.tracks.iter().zip(&b.tracks) {
        let label = recording_label(&x.title);
        let first_credit = x
            .credits
            .first()
            .zip(y.credits.first())
            .is_some_and(|(a, b)| !key(a).is_empty() && key(a) == key(b));
        let guest_credits = |track: &Track| {
            track
                .credits
                .iter()
                .skip(1)
                .map(|name| key(name))
                .collect::<HashSet<_>>()
        };
        let gx = guest_credits(x);
        let gy = guest_credits(y);
        let isrc_conflict = x
            .isrc
            .as_deref()
            .filter(|code| valid_isrc(code))
            .zip(y.isrc.as_deref().filter(|code| valid_isrc(code)))
            .is_some_and(|(x, y)| x != y);
        let delta = x.duration_ms.abs_diff(y.duration_ms);
        if x.position <= previous
            || x.position != y.position
            || x.position.0 == 0
            || x.position.1 == 0
            || x.duration_ms == 0
            || y.duration_ms == 0
            || delta > 7_000
            || label.is_empty()
            || label != recording_label(&y.title)
            || !first_credit
            || (!gx.is_empty() && !gy.is_empty() && gx != gy)
            || isrc_conflict
        {
            return None;
        }
        near += usize::from(delta <= 2_500);
        previous = x.position;
        titles.insert(label);
    }
    if titles.len() < 5 || near * 10 < a.tracks.len() * 9 {
        return None;
    }
    let gtin_matches = a
        .standard_id
        .as_deref()
        .and_then(gtin)
        .zip(b.standard_id.as_deref().and_then(gtin))
        .is_some_and(|(a, b)| a == b);
    // Regional issues may identify the same primary artist. Do not use that
    // evidence to fold the actual releases when edition IDs differ, or when
    // even one recording duration falls outside the normal tolerance.
    Some(near == a.tracks.len() && gtin_matches)
}

pub(crate) fn same_edition(a: &Release, b: &Release) -> bool {
    signature(a, b).is_some() || comparable_editions(a, b) == Some(true)
}

/// Caller selects only releases with a verified primary artist. This function
/// carries no artist/profile identity across the provider boundary on its own.
pub(crate) fn compare(a: &[Release], b: &[Release]) -> Option<Evidence> {
    let mut independent = Vec::<HashSet<String>>::new();
    let mut strong = false;
    let mut parallel_editions = false;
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
        let exact = signature(left, right);
        let parallel = exact.is_none() && comparable_editions(left, right).is_some();
        if exact.is_some() || parallel {
            let recordings: HashSet<_> = left
                .tracks
                .iter()
                .map(|track| recording_label(&track.title))
                .collect();
            if independent
                .iter()
                .all(|votes| votes.is_disjoint(&recordings))
            {
                independent.push(recordings);
                parallel_editions |= parallel;
            }
            strong |= exact == Some(true);
        }
    }
    if strong {
        Some(Evidence::StandardIdentifiers)
    } else if independent.len() >= 2 {
        Some(if parallel_editions {
            Evidence::ParallelEditions
        } else {
            Evidence::MultipleReleases
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
