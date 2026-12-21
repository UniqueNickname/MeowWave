//! LRC parser (docs/LYRICS.md, ADR-13).
//!
//! Timestamps use `mm:ss.cc` (minutes:seconds.centiseconds). An `offset:` tag
//! shifts every marker. Equal timestamps keep the original line order (stable).
//! Garbage lines are skipped. An empty or absent LRC falls back to plain text.

use super::{
    candidate::{MAX_LINES, MAX_TEXT_BYTES},
    LyricsFormat, LyricsLine, LyricsText,
};

/// Parse an LRC string into synchronized lines plus a global offset.
///
/// Returns `None` when the source has no usable markers — the caller then
/// falls back to plain text (docs/LYRICS.md: empty LRC → plain).
pub fn parse_lrc(source: &str) -> Option<LyricsText> {
    if source.len() > MAX_TEXT_BYTES {
        return None;
    }
    let mut output_bytes = 0_usize;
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
            output_bytes = output_bytes.checked_add(timestamps.len().checked_mul(text.len())?)?;
            if lines.len() + timestamps.len() > MAX_LINES || output_bytes > MAX_TEXT_BYTES {
                return None;
            }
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
    lines.sort_by_key(|line| line.timestamp_ms);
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
pub fn current_line(
    text: &LyricsText,
    position_ms: u64,
    user_offset_ms: i64,
) -> Option<&LyricsLine> {
    let effective =
        i128::from(position_ms) + i128::from(user_offset_ms) - i128::from(text.offset_ms);
    // Last marker ≤ effective position; equal timestamps keep original order.
    text.lines.iter().rev().find(|line| {
        line.timestamp_ms
            .is_some_and(|ts| i128::from(ts) <= effective)
    })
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
    let sign = if value.starts_with('-') { -1 } else { 1 };
    let body = value.trim_start_matches('-').trim_start_matches('+');
    parse_timestamp_ms(body)
        .and_then(|ms| i64::try_from(ms).ok())
        .and_then(|ms| ms.checked_mul(sign))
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
                        cursor += ch.len_utf8();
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
    let (minutes, rest) = marker.split_once(':')?;
    let minutes = minutes.parse::<u64>().ok()?;
    let (seconds, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    let seconds = seconds.parse::<u64>().ok()?;
    if seconds >= 60 {
        return None;
    }
    let millis = match fraction.len() {
        0 if !rest.contains('.') => 0,
        1..=3 if fraction.bytes().all(|byte| byte.is_ascii_digit()) => {
            fraction.parse::<u64>().ok()? * 10_u64.pow(3 - fraction.len() as u32)
        }
        _ => return None,
    };
    minutes
        .checked_mul(60_000)?
        .checked_add(seconds * 1_000)?
        .checked_add(millis)
}

#[cfg(test)]
mod tests;
