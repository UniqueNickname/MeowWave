//! Conservative comparison of server-observed, primary-artist release evidence.
use std::collections::HashSet;
pub(crate) mod bilingual_profile;
pub(super) mod localized;
pub(crate) mod search_cards;
pub(super) mod strength;
#[cfg(test)]
mod tests;

#[derive(Clone, serde::Serialize)]
pub(crate) struct Track {
    pub title: String,
    pub position: (u16, u16),
    pub duration_ms: u64,
    pub credits: Vec<String>,
    pub isrc: Option<String>,
}

#[derive(Clone, serde::Serialize)]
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
    RecordingCredits { recordings: u8, isrc: bool },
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

pub(crate) fn valid_isrc(raw: &str) -> bool {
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
    signature_with_dates(a, b, date_matches)
}

// Full-width brackets are a display convention, not a change of version.
fn track_label(title: &str) -> String {
    key(&title.replace('（', "(").replace('）', ")"))
}

fn signature_with_dates(
    a: &Release,
    b: &Release,
    date_compatible: fn(&str, &str) -> bool,
) -> Option<bool> {
    let label = title(a);
    if label.is_empty()
        || label != title(b)
        || a.kind != b.kind
        || !matches!(a.kind.as_str(), "album" | "ep" | "single")
        || !a
            .date
            .as_deref()
            .zip(b.date.as_deref())
            .is_some_and(|(x, y)| date_compatible(x, y))
        || a.tracks.is_empty()
        || a.tracks.len() != b.tracks.len()
        || a.tracks.len() > 100
    {
        return None;
    }
    let mut codes = HashSet::new();
    let mut previous = (0, 0);
    for (x, y) in a.tracks.iter().zip(&b.tracks) {
        let label = track_label(&x.title);
        if x.position <= previous
            || x.position != y.position
            || x.position.0 == 0
            || x.position.1 == 0
            || x.duration_ms == 0
            || y.duration_ms == 0
            || x.duration_ms.abs_diff(y.duration_ms) > 2500
            || label.is_empty()
            || label != track_label(&y.title)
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
    let title = track_label(title);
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
    let all_near = ordered_overlap(&a.tracks, &b.tracks, version_label)?;
    let gtin_matches = a
        .standard_id
        .as_deref()
        .and_then(gtin)
        .zip(b.standard_id.as_deref().and_then(gtin))
        .is_some_and(|(a, b)| a == b);
    // Regional issues may identify the same primary artist. Do not use that
    // evidence to fold the actual releases when edition IDs differ, or when
    // even one recording duration falls outside the normal tolerance.
    Some(all_near && gtin_matches)
}

fn compatible_credits(x: &Track, y: &Track) -> bool {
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
    first_credit && (gx.is_empty() || gy.is_empty() || gx == gy)
}

fn ordered_overlap(a: &[Track], b: &[Track], label_for: impl Fn(&str) -> String) -> Option<bool> {
    let mut near = 0;
    let mut previous = (0, 0);
    let mut titles = HashSet::new();
    for (x, y) in a.iter().zip(b) {
        let label = label_for(&x.title);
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
            || label != label_for(&y.title)
            || !compatible_credits(x, y)
            || isrc_conflict
        {
            return None;
        }
        near += usize::from(delta <= 2_500);
        previous = x.position;
        titles.insert(label);
    }
    if titles.len() < 5 || near * 10 < a.len() * 9 {
        return None;
    }
    Some(near == a.len())
}

fn deluxe_stem(label: &str) -> Option<&str> {
    [" (deluxe edition)", " (deluxe)"]
        .into_iter()
        .find_map(|suffix| label.strip_suffix(suffix))
        .filter(|stem| !stem.is_empty())
}

pub(crate) fn family_label(raw: &str) -> String {
    let label = release_label(raw);
    deluxe_stem(&label).unwrap_or(&label).to_owned()
}

fn deluxe_overlap(a: &Release, b: &Release) -> bool {
    let (base, deluxe) = match (
        deluxe_stem(&title(a)).is_some(),
        deluxe_stem(&title(b)).is_some(),
    ) {
        (false, true) => (a, b),
        (true, false) => (b, a),
        _ => return false,
    };
    let n = base.tracks.len();
    let parse = |raw: &str| {
        time::Date::parse(raw, &time::format_description::well_known::Iso8601::DATE).ok()
    };
    matches!(base.kind.as_str(), "album" | "unknown")
        && matches!(deluxe.kind.as_str(), "album" | "unknown")
        && family_label(&base.title) == family_label(&deluxe.title)
        && (5..=100).contains(&n)
        && (n + 1..=100).contains(&deluxe.tracks.len())
        && base
            .date
            .as_deref()
            .and_then(parse)
            .zip(deluxe.date.as_deref().and_then(parse))
            .is_some_and(|(a, b)| (0..=730).contains(&(b - a).whole_days()))
        && ordered_overlap(&base.tracks, &deluxe.tracks[..n], version_label).is_some()
}

pub(crate) fn version_label(raw: &str) -> String {
    key(&recording_label(raw)
        .replace(" - ", " ")
        .replace(['(', ')', '[', ']'], " "))
}

// A one-day offset or a storefront's Single/EP classification can
// differ for the same card. Require the full strict track signature and
// this proof can support presentation aliases, not recording or catalog entity identity.
pub(crate) fn same_release_card_content(a: &Release, b: &Release) -> bool {
    if a.kind == b.kind {
        return signature_with_dates(a, b, close_dates).is_some();
    }
    if !matches!(
        (a.kind.as_str(), b.kind.as_str()),
        ("single", "ep") | ("ep", "single")
    ) {
        return false;
    }
    let mut other = b.clone();
    other.kind.clone_from(&a.kind);
    signature(a, &other).is_some()
}

// For a shared edition identifier, exact recording codes can reconcile
// translated track names. Without both standard identifiers, retain the
// ordinary title and credit checks. This never votes based on durations alone.
pub(crate) fn can_corroborate_isrc(a: &Release, b: &Release) -> bool {
    let shared_edition = a
        .standard_id
        .as_deref()
        .and_then(gtin)
        .zip(b.standard_id.as_deref().and_then(gtin))
        .is_some_and(|(x, y)| x == y);
    if !shared_edition
        || title(a).is_empty()
        || title(a) != title(b)
        || a.kind != b.kind
        || !matches!(a.kind.as_str(), "album" | "ep")
        || !a
            .date
            .as_deref()
            .zip(b.date.as_deref())
            .is_some_and(|(x, y)| close_dates(x, y))
        || a.tracks.len() != b.tracks.len()
        || !(2..=100).contains(&a.tracks.len())
    {
        return false;
    }

    let mut previous = (0, 0);
    for (left, right) in a.tracks.iter().zip(&b.tracks) {
        if left.position <= previous
            || left.position != right.position
            || left.position.0 == 0
            || left.position.1 == 0
            || left.duration_ms == 0
            || right.duration_ms == 0
            || left.duration_ms.abs_diff(right.duration_ms) > 2_500
            || !compatible_credits(left, right)
        {
            return false;
        }
        if let (Some(x), Some(y)) = (
            left.isrc.as_deref().filter(|code| valid_isrc(code)),
            right.isrc.as_deref().filter(|code| valid_isrc(code)),
        ) {
            if x != y {
                return false;
            }
        }
        previous = left.position;
    }
    b.tracks
        .iter()
        .filter_map(|t| t.isrc.as_deref().filter(|code| valid_isrc(code)))
        .collect::<HashSet<_>>()
        .len()
        >= 2
}

pub(crate) fn exact_album_recording_ids(a: &Release, b: &Release) -> bool {
    can_corroborate_isrc(a, b)
        && a.tracks.iter().zip(&b.tracks).all(|(a, b)| {
            version_label(&a.title) == version_label(&b.title)
                || a.isrc
                    .as_deref()
                    .is_some_and(|code| valid_isrc(code) && b.isrc.as_deref() == Some(code))
        })
        && a.tracks
            .iter()
            .zip(&b.tracks)
            .filter_map(|(a, b)| {
                let code = a.isrc.as_deref().filter(|code| valid_isrc(code))?;
                (Some(code) == b.isrc.as_deref()).then_some(code)
            })
            .collect::<HashSet<_>>()
            .len()
            >= 2
}

pub(crate) fn same_edition(a: &Release, b: &Release) -> bool {
    signature(a, b).is_some() || comparable_editions(a, b) == Some(true)
}

/// Caller selects only releases with a verified primary artist. This function
/// carries no artist/profile identity across the provider boundary on its own.
pub(crate) fn compare(a: &[Release], b: &[Release]) -> Option<Evidence> {
    let mut independent = Vec::<HashSet<String>>::new();
    let mut strong = false;
    let mut formats = Vec::new();
    let mut parallel_editions = false;
    for left in a {
        let label = title(left);
        // Multiple issues of the same title are not distinct evidence. A
        // version that cannot be unambiguously paired is skipped altogether.
        if a.iter().filter(|release| title(release) == label).count() != 1 {
            continue;
        }
        let family = family_label(&left.title);
        let mut matches = b.iter().filter(|release| title(release) == label);
        let right = match (matches.next(), matches.next()) {
            (Some(right), None) => right,
            (None, None)
                if a.iter()
                    .filter(|r| family_label(&r.title) == family)
                    .count()
                    == 1 =>
            {
                let mut editions = b.iter().filter(|r| family_label(&r.title) == family);
                match (editions.next(), editions.next()) {
                    (Some(right), None) => right,
                    _ => continue,
                }
            }
            _ => continue,
        };
        let exact = signature(left, right);
        let parallel = exact.is_none()
            && (comparable_editions(left, right).is_some()
                || deluxe_overlap(left, right)
                || (left.kind == "single"
                    && left.tracks.len() == 1
                    && signature_with_dates(left, right, close_dates).is_some()));
        let format = strength::storefront_album_format(left, right);
        if exact.is_some() || parallel || format {
            let recordings: HashSet<_> = left
                .tracks
                .iter()
                .take(right.tracks.len())
                .map(|track| version_label(&track.title))
                .collect();
            if format {
                formats.push(recordings);
                continue;
            }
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
    } else if independent
        .iter()
        .any(|vote| formats.iter().any(|format| vote.is_disjoint(format)))
    {
        Some(Evidence::ParallelEditions)
    } else {
        None
    }
}

/// Explicit administrator decisions may reconcile translated labels, but they
/// cannot override a known version, track layout or standard-code conflict.
pub(super) fn manually_compatible_editions(a: &Release, b: &Release) -> bool {
    use localized::version_markers;
    let dates = a.date.as_deref().zip(b.date.as_deref());
    let compatible_kind = a.kind == b.kind && matches!(a.kind.as_str(), "album" | "ep" | "single")
        || matches!(
            (a.kind.as_str(), b.kind.as_str()),
            ("single", "ep") | ("ep", "single")
        );
    compatible_kind
        && dates.is_none_or(|(x, y)| close_dates(x, y) || date_matches(x, y))
        && version_markers(&a.title).eq(version_markers(&b.title))
        && a.standard_id
            .as_deref()
            .and_then(gtin)
            .zip(b.standard_id.as_deref().and_then(gtin))
            .is_none_or(|(x, y)| x == y)
        && !a.tracks.is_empty()
        && a.tracks.len() == b.tracks.len()
        && a.tracks.iter().zip(&b.tracks).all(|(x, y)| {
            x.position == y.position
                && x.position.0 > 0
                && x.position.1 > 0
                && x.duration_ms > 0
                && y.duration_ms > 0
                && x.duration_ms.abs_diff(y.duration_ms) <= 2_500
                && compatible_credits(x, y)
                && version_markers(&x.title).eq(version_markers(&y.title))
                && x.isrc
                    .as_deref()
                    .filter(|id| valid_isrc(id))
                    .zip(y.isrc.as_deref().filter(|id| valid_isrc(id)))
                    .is_none_or(|(x, y)| x == y)
        })
}
