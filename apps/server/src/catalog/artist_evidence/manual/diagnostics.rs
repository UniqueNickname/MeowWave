//! Evidence for a read-only, blocked local-administrator preview.
use std::collections::BTreeMap;

use serde::Serialize;

use super::{compatible_editions, Release, Track, DURATION_TOLERANCE_MS};
use crate::catalog::artist_evidence::{search_cards, valid_isrc};

const MAX_DURATION_DIFFERENCES: usize = 20;
const MAX_LABEL_BYTES: usize = 300;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum MergeBlockerKind {
    Duration,
    Edition,
}

#[derive(Serialize)]
pub(in crate::catalog) struct MergeBlocker {
    kind: MergeBlockerKind,
    duration_differences: Vec<DurationDifference>,
}

#[derive(Serialize)]
struct DurationDifference {
    disc: u16,
    position: u16,
    title: String,
    durations_ms: [u64; 2],
}

impl MergeBlocker {
    pub(in crate::catalog) fn compared_editions(left: &Release, right: &Release) -> Self {
        let kind = if compatible_editions(left, right, |_, _, _| true) {
            MergeBlockerKind::Duration
        } else {
            MergeBlockerKind::Edition
        };
        let left_by_position = unique_positions(&left.tracks);
        let right_by_position = unique_positions(&right.tracks);
        let duration_differences = left_by_position
            .into_iter()
            .filter_map(|((disc, position), a)| {
                let a = a?;
                let b = right_by_position
                    .get(&(disc, position))
                    .copied()
                    .flatten()?;
                if a.duration_ms == 0
                    || b.duration_ms == 0
                    || a.duration_ms.abs_diff(b.duration_ms) <= DURATION_TOLERANCE_MS
                    || !tracks_are_comparable(a, b)
                {
                    return None;
                }
                let title = safe_title(&a.title).or_else(|| safe_title(&b.title))?;
                Some(DurationDifference {
                    disc,
                    position,
                    title: title.to_owned(),
                    durations_ms: [a.duration_ms, b.duration_ms],
                })
            })
            .take(MAX_DURATION_DIFFERENCES)
            .collect();
        Self {
            kind,
            duration_differences,
        }
    }
}

fn unique_positions(tracks: &[Track]) -> BTreeMap<(u16, u16), Option<&Track>> {
    let mut rows = BTreeMap::new();
    for track in tracks
        .iter()
        .filter(|track| track.position.0 > 0 && track.position.1 > 0)
    {
        rows.entry(track.position)
            .and_modify(|row| *row = None)
            .or_insert(Some(track));
    }
    rows
}

fn tracks_are_comparable(a: &Track, b: &Track) -> bool {
    fn code(track: &Track) -> Option<&str> {
        track.isrc.as_deref().filter(|code| valid_isrc(code))
    }
    let normalized = search_cards::label(&a.title);
    // This is a comparison of observed rows, not a claim that the
    // recordings are interchangeable. A conflicting ISRC can block the
    // edition while equivalent labels still let the user compare lengths.
    (!normalized.is_empty() && normalized == search_cards::label(&b.title))
        || code(a)
            .zip(code(b))
            .is_some_and(|(first, second)| first == second)
}

fn safe_title(value: &str) -> Option<&str> {
    let title = value.trim();
    (!title.is_empty() && title.len() <= MAX_LABEL_BYTES && !title.chars().any(char::is_control))
        .then_some(title)
}

#[cfg(test)]
mod tests;
