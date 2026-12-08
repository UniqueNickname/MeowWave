//! LRC parser (docs/LYRICS.md, ADR-13).
//!
//! Timestamps use `mm:ss.cc` (minutes:seconds.centiseconds). An `offset:` tag
//! shifts every marker. Equal timestamps keep the original line order (stable).
//! Garbage lines are skipped. An empty or absent LRC falls back to plain text.

use super::{LyricsFormat, LyricsLine, LyricsText};

/// Parse an LRC string into synchronized lines plus a global offset.
///
/// Returns `None` when the source has no usable markers — the caller then
/// falls back to plain text (docs/LYRICS.md: empty LRC → plain).
pub(crate) fn parse_lrc(source: &str) -> Option<LyricsText> {
    let mut offset_ms = 0i64;
    let mut lines = Vec::new();

    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Offset tag: [offset:...] or offset: ...
        if let Some(offset) = parse_offset_tag(trimmed) {
            offset_ms = offset;
            continue;
        }
        // Timestamped line: one or more [mm:ss.cc] markers followed by text.
        let (timestamps, text) = parse_timestamped(trimmed);
        if !timestamps.is_empty() && !text.is_empty() {
            for timestamp in timestamps {
                lines.push(LyricsLine {
                    timestamp_ms: Some(timestamp),
                    text: text.clone(),
                });
            }
            continue;
        }
        // Garbage lines (no markers, no usable text) are skipped silently.
    }

    if lines.is_empty() {
        return None;
    }
    Some(LyricsText {
        format: LyricsFormat::Lrc,
        lines,
        offset_ms,
    })
}

/// Current line selection: the last marker ≤ playback position, adjusted by
/// the signed user offset (docs/LYRICS.md: current line — last marker ≤
/// position with user offset). A positive offset pushes the effective
/// position forward; a negative offset pulls it back.
pub(crate) fn current_line(
    text: &LyricsText,
    position_ms: u64,
    user_offset_ms: i64,
) -> Option<&LyricsLine> {
    let effective = position_ms
        .checked_add_signed(user_offset_ms)
        .unwrap_or(0);
    // Last marker ≤ effective position; equal timestamps keep original order.
    text.lines
        .iter()
        .rev()
        .find(|line| line.timestamp_ms.map(|ts| ts <= effective).unwrap_or(false))
}

fn parse_offset_tag(line: &str) -> Option<i64> {
    // [offset:10000] or offset: 10000 or [offset:±mm:ss.cc]
    if let Some(rest) = line.strip_prefix("[offset:") {
        if let Some(value) = rest.strip_suffix("]") {
            return parse_offset_value(value);
        }
    }
    if let Some(value) = line.strip_prefix("offset:") {
        return parse_offset_value(value.trim());
    }
    None
}

fn parse_offset_value(value: &str) -> Option<i64> {
    // Pure integer milliseconds, or a signed mm:ss.cc timestamp.
    if let Some(ms) = parse_milliseconds(value) {
        return Some(ms);
    }
    let sign = if value.starts_with('-') {
        -1
    } else {
        1
    };
    let body = value
        .trim_start_matches('-')
        .trim_start_matches('+');
    parse_timestamp_ms(body).map(|ms| sign * ms as i64)
}

fn parse_milliseconds(value: &str) -> Option<i64> {
    value.parse::<i64>().ok()
}

/// Extract leading timestamp markers and the remaining text from a line.
fn parse_timestamped(line: &str) -> (Vec<u64>, String) {
    let mut timestamps = Vec::new();
    let mut cursor = 0usize;

    // Consume consecutive [mm:ss.cc] (or garbage) markers from the start.
    while cursor < line.len() {
        let tail = &line[cursor..];
        if !tail.starts_with('[') {
            break;
        }
        match tail.find(']') {
            Some(end) => {
                let marker = &tail[..end + 1];
                if let Some(ms) = parse_timestamp_ms(&marker[1..marker.len() - 1]) {
                    timestamps.push(ms);
                }
                // Garbage marker (unparseable) is skipped, not recorded.
                cursor += end + 1;
                // Skip whitespace between the last marker and the text.
                while cursor < line.len() {
                    let ch = line[cursor..].chars().next().unwrap();
                    if ch.is_whitespace() {
                        cursor += 1;
                    } else {
                        break;
                    }
                }
            }
            None => break,
        }
    }

    let text = line[cursor..].trim().to_string();
    (timestamps, text)
}

fn parse_timestamp_ms(marker: &str) -> Option<u64> {
    // mm:ss.cc → milliseconds. Also accepts mm:ss without centiseconds.
    let (minutes, seconds, centis) = parse_parts(marker)?;
    Some(minutes * 60_000 + seconds * 1_000 + centis * 10)
}

fn parse_parts(marker: &str) -> Option<(u64, u64, u64)> {
    // mm:ss.cc or mm:ss
    if let Some(colon) = marker.find(':') {
        let minutes = marker[..colon].parse::<u64>().ok()?;
        let rest = &marker[colon + 1..];
        if let Some(dot) = rest.find('.') {
            let seconds = rest[..dot].parse::<u64>().ok()?;
            let centis = rest[dot + 1..].parse::<u64>().ok()?;
            Some((minutes, seconds, centis))
        } else {
            let seconds = rest.parse::<u64>().ok()?;
            Some((minutes, seconds, 0))
        }
    } else {
        None
    }
}

#[cfg(test)]
mod tests;