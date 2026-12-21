//! Select among identity-checked foreground responses without editing originals.
use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;

use super::{
    candidate::{Granularity, IdentityEvidence, TextKind, Timeline},
    provider::ResolvedLyrics,
    LyricsFormat, LyricsQuery, LyricsText,
};

pub const REVISION: u16 = 1;
const MAX_INPUTS: usize = 8;
const MAX_COMPARE_CHARS: usize = 16_384;

pub struct Input<'a> {
    pub provider: &'static str,
    pub priority: u8,
    pub resolved: &'a ResolvedLyrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    Identity,
    NotOriginal,
    Empty,
    Instrumental,
}

impl Rejection {
    pub fn code(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::NotOriginal => "not_original",
            Self::Empty => "empty_text",
            Self::Instrumental => "instrumental",
        }
    }
}

pub struct Selection {
    pub index: Option<usize>,
    pub rejected: Vec<(usize, Rejection)>,
    pub invalid_timing: Vec<usize>,
}

struct Score<'a> {
    index: usize,
    upstream: &'a str,
    priority: u8,
    text: Vec<char>,
    grams: HashMap<[char; 3], usize>,
    line: bool,
    word_ratio: usize,
    identity: bool,
}

fn normalized(text: &LyricsText) -> Vec<char> {
    // Keep order and repeated lyrics; case and punctuation are comparison-only.
    text.lines
        .iter()
        .flat_map(|line| line.text.nfkc().flat_map(char::to_lowercase))
        .filter(|ch| ch.is_alphanumeric())
        .take(MAX_COMPARE_CHARS + 1)
        .collect()
}

fn grams(text: &[char]) -> HashMap<[char; 3], usize> {
    let mut counts = HashMap::new();
    for triple in text.windows(3) {
        *counts.entry([triple[0], triple[1], triple[2]]).or_default() += 1;
    }
    counts
}

fn agrees(a: &Score<'_>, b: &Score<'_>) -> bool {
    if a.text.len().max(b.text.len()) > MAX_COMPARE_CHARS {
        return false;
    }
    if a.text == b.text {
        return true;
    }
    if a.text.len().min(b.text.len()) < 24 {
        return false;
    }
    let intersection: usize = a
        .grams
        .iter()
        .map(|(g, n)| b.grams.get(g).map_or(0, |m| *m.min(n)))
        .sum();
    200 * intersection >= 90 * (a.text.len() + b.text.len() - 4)
}

fn sane_lines(text: &LyricsText, duration: Option<u64>) -> bool {
    if text.format != LyricsFormat::Lrc {
        return false;
    }
    let mut last = 0;
    let mut nonempty = 0;
    let mut advancing = false;
    let max = i128::from(duration.unwrap_or(86_400_000));
    for line in text
        .lines
        .iter()
        .filter(|line| !line.text.trim().is_empty())
    {
        let Some(time) = line.timestamp_ms else {
            return false;
        };
        if time < last || i128::from(time) + i128::from(text.offset_ms) > max {
            return false;
        }
        advancing |= time > last && nonempty > 0;
        last = time;
        nonempty += 1;
    }
    nonempty == 1 || advancing
}

fn version(value: Option<&str>) -> &str {
    match value {
        None | Some("unknown" | "original") => "original",
        Some(other) => other,
    }
}

fn word_coverage(timeline: &Timeline, display: &[char]) -> usize {
    if display.is_empty() || display.len() > MAX_COMPARE_CHARS {
        return 0;
    }
    let timed: Vec<_> = timeline
        .spans
        .iter()
        .flat_map(|span| span.text.nfkc().flat_map(char::to_lowercase))
        .filter(|ch| ch.is_alphanumeric())
        .take(MAX_COMPARE_CHARS + 1)
        .collect();
    if timed.is_empty() || timed.len() > display.len() {
        return 0;
    }
    let mut next = 0;
    for ch in display {
        if Some(ch) == timed.get(next) {
            next += 1;
        }
    }
    if next == timed.len() {
        100 * next / display.len()
    } else {
        0
    }
}

fn assess<'a>(
    index: usize,
    input: &'a Input<'a>,
    query: &LyricsQuery,
) -> Result<Score<'a>, Rejection> {
    let entry = input.resolved;
    let evidence = entry.metadata.as_ref();
    let mut upstream = input.provider;
    if let Some(metadata) = evidence {
        if metadata.instrumental == Some(true) {
            return Err(Rejection::Instrumental);
        }
        if metadata.kind != TextKind::Original {
            return Err(Rejection::NotOriginal);
        }
        if metadata.rejection.is_some()
            || metadata.provider != input.provider
            || version(metadata.version_kind.as_deref()) != version(query.version_kind.as_deref())
            || metadata.identity_evidence.is_empty()
        {
            return Err(Rejection::Identity);
        }
        // Do not use unknown enrichment to improve rank or vote as a new upstream.
        if metadata.valid(input.provider, &entry.text, query.duration_ms) {
            upstream = &metadata.upstream_group;
        } else {
            let mut identity = metadata.clone();
            identity.timeline = None;
            if !identity.valid(input.provider, &entry.text, query.duration_ms) {
                return Err(Rejection::Identity);
            }
            upstream = &metadata.upstream_group;
        }
    }
    let text = normalized(&entry.text);
    if text.is_empty()
        && !entry
            .text
            .lines
            .iter()
            .any(|line| !line.text.trim().is_empty())
    {
        return Err(Rejection::Empty);
    }
    let line = sane_lines(&entry.text, query.duration_ms);
    let word_ratio = if line {
        evidence
            .filter(|metadata| metadata.valid(input.provider, &entry.text, query.duration_ms))
            .and_then(|metadata| metadata.timeline.as_ref())
            .filter(|timeline| {
                matches!(
                    timeline.granularity,
                    Granularity::Word | Granularity::Syllable
                )
            })
            .map_or(0, |timeline| word_coverage(timeline, &text))
    } else {
        0
    };
    Ok(Score {
        index,
        upstream,
        priority: input.priority,
        grams: grams(&text),
        text,
        line,
        word_ratio,
        identity: evidence.is_some_and(|metadata| {
            metadata
                .identity_evidence
                .contains(&IdentityEvidence::ProviderRecordingId)
        }),
    })
}

pub fn select(inputs: &[Input<'_>], query: &LyricsQuery) -> Selection {
    let mut accepted = Vec::new();
    let mut selection = Selection {
        index: None,
        rejected: Vec::new(),
        invalid_timing: Vec::new(),
    };
    for (i, input) in inputs.iter().take(MAX_INPUTS).enumerate() {
        match assess(i, input, query) {
            Ok(score) => {
                if input.resolved.text.format == LyricsFormat::Lrc && !score.line {
                    selection.invalid_timing.push(i);
                }
                accepted.push(score);
            }
            Err(reason) => selection.rejected.push((i, reason)),
        }
    }
    selection.index = accepted
        .iter()
        .max_by_key(|a| {
            let mut voters = std::collections::HashSet::from([a.upstream]);
            for b in &accepted {
                if !a.text.is_empty() && agrees(a, b) {
                    voters.insert(b.upstream);
                }
            }
            (
                voters.len(),
                a.line,
                a.word_ratio,
                std::cmp::Reverse(a.priority),
                a.identity,
                std::cmp::Reverse(a.index),
            )
        })
        .map(|score| score.index);
    selection
}

pub fn without_invalid_timing(mut text: LyricsText) -> LyricsText {
    text.format = LyricsFormat::Plain;
    text.offset_ms = 0;
    for line in &mut text.lines {
        line.timestamp_ms = None;
    }
    text
}

#[cfg(test)]
mod tests;
