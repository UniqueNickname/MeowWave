use super::*;
use crate::lyrics::{LyricsFormat, LyricsLine, LyricsText};

#[test]
fn lrc_parses_mm_ss_cc_timestamps_into_milliseconds() {
    let source = "[00:30.00]First line\n[02:30.50]Second line\n[05:00]Third line";
    let text = parse_lrc(source).unwrap();
    assert_eq!(text.format, LyricsFormat::Lrc);
    assert_eq!(text.lines.len(), 3);
    // 00:30.00 → 30s * 1000 + 0 centis * 10 = 30000ms
    assert_eq!(text.lines[0].timestamp_ms, Some(30_000));
    assert_eq!(text.lines[0].text, "First line");
    // 02:30.50 → 2*60000 + 30*1000 + 50*10 = 150500ms
    assert_eq!(text.lines[1].timestamp_ms, Some(150_500));
    // 05:00 → 5*60000 = 300000ms (no centiseconds)
    assert_eq!(text.lines[2].timestamp_ms, Some(300_000));
    assert_eq!(text.lines[2].text, "Third line");
}

#[test]
fn lrc_offset_tag_shifts_all_markers() {
    let source = "[offset:10000]\n[00:30.00]Line A\n[01:00.00]Line B";
    let text = parse_lrc(source).unwrap();
    assert_eq!(text.offset_ms, 10_000);
    assert_eq!(text.lines[0].timestamp_ms, Some(30_000));
    assert_eq!(text.lines[1].timestamp_ms, Some(60_000));
}

#[test]
fn lrc_signed_offset_is_accepted() {
    let source = "[offset:-5000]\n[00:30.00]Line";
    let text = parse_lrc(source).unwrap();
    assert_eq!(text.offset_ms, -5_000);
}

#[test]
fn lrc_garbage_lines_are_skipped() {
    let source =
        "not a timestamp line\n[abc:zz]garbage marker\nplain text only\n[00:30.00]Valid line";
    let text = parse_lrc(source).unwrap();
    // Only the valid marker line survives; garbage and plain-only lines are skipped.
    assert_eq!(text.lines.len(), 1);
    assert_eq!(text.lines[0].timestamp_ms, Some(30_000));
    assert_eq!(text.lines[0].text, "Valid line");
}

#[test]
fn lrc_empty_source_falls_back_to_none() {
    let text = parse_lrc("");
    assert!(text.is_none());
    let text = parse_lrc("just some words, no markers");
    assert!(text.is_none());
    // Empty LRC → plain (docs/LYRICS.md).
    assert!(text.is_none());
}

#[test]
fn lrc_equal_timestamps_keep_original_order() {
    let source = "[00:30.00]First\n[00:30.00]Second\n[01:00.00]Third";
    let text = parse_lrc(source).unwrap();
    // Two markers at 30000ms; original order preserved (stable).
    assert_eq!(text.lines[0].text, "First");
    assert_eq!(text.lines[1].text, "Second");
    assert_eq!(text.lines[2].text, "Third");
    assert_eq!(text.lines[0].timestamp_ms, Some(30_000));
    assert_eq!(text.lines[1].timestamp_ms, Some(30_000));
}

#[test]
fn current_line_picks_last_marker_at_or_below_position() {
    let text = LyricsText {
        format: LyricsFormat::Lrc,
        lines: vec![
            LyricsLine {
                timestamp_ms: Some(30_000),
                text: "A".into(),
            },
            LyricsLine {
                timestamp_ms: Some(60_000),
                text: "B".into(),
            },
            LyricsLine {
                timestamp_ms: Some(90_000),
                text: "C".into(),
            },
        ],
        offset_ms: 0,
    };
    // Position 50000 → markers 30000, 60000, 90000. Last ≤ 50000 is A (30000).
    let line = current_line(&text, 50_000, 0).unwrap();
    assert_eq!(line.text, "A");
    // Position 70000 → last ≤ 70000 is B (60000).
    let line = current_line(&text, 70_000, 0).unwrap();
    assert_eq!(line.text, "B");
    // Position 100000 → last ≤ 100000 is C (90000).
    let line = current_line(&text, 100_000, 0).unwrap();
    assert_eq!(line.text, "C");
}

#[test]
fn current_line_applies_signed_user_offset() {
    let text = LyricsText {
        format: LyricsFormat::Lrc,
        lines: vec![
            LyricsLine {
                timestamp_ms: Some(30_000),
                text: "A".into(),
            },
            LyricsLine {
                timestamp_ms: Some(60_000),
                text: "B".into(),
            },
        ],
        offset_ms: 0,
    };
    // Position 70000 with user offset -10000 → effective 60000 → last ≤ 60000 is B.
    let line = current_line(&text, 70_000, -10_000).unwrap();
    assert_eq!(line.text, "B");
    // Position 70000 with user offset +10000 → effective 80000 → last ≤ 80000 is B.
    let line = current_line(&text, 70_000, 10_000).unwrap();
    assert_eq!(line.text, "B");
    // Position 70000 with user offset +30000 → effective 100000 → no marker ≤ 100000
    // (max is 60000), so the last ≤ 100000 is still B.
    let line = current_line(&text, 70_000, 30_000).unwrap();
    assert_eq!(line.text, "B");
}

#[test]
fn current_line_with_no_markers_returns_none() {
    let text = LyricsText {
        format: LyricsFormat::Plain,
        lines: vec![],
        offset_ms: 0,
    };
    assert!(current_line(&text, 50_000, 0).is_none());
}

#[test]
fn fractional_seconds_sorting_and_unicode() {
    let text = parse_lrc("[00:02.500]B\n[00:01.5]　A\n[00:01.50]C\n[00:01.500]D").unwrap();
    assert_eq!(
        text.lines
            .iter()
            .map(|line| (line.timestamp_ms, line.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (Some(1500), "A"),
            (Some(1500), "C"),
            (Some(1500), "D"),
            (Some(2500), "B")
        ]
    );
}

#[test]
fn malformed_and_overflowing_markers_are_rejected() {
    assert!(parse_lrc("[18446744073709551615:00]overflow").is_none());
    assert!(parse_lrc("[00:60]invalid").is_none());
    assert!(parse_lrc("[00:01.1234]invalid").is_none());
}

#[test]
fn source_offset_delays_markers_and_user_offset_advances_position() {
    let text = parse_lrc("[offset:500]\n[00:01.000]A").unwrap();
    assert!(current_line(&text, 1499, 0).is_none());
    assert_eq!(current_line(&text, 1500, 0).unwrap().text, "A");
    assert_eq!(current_line(&text, 1000, 500).unwrap().text, "A");
    assert!(current_line(&text, 0, i64::MIN).is_none());
}

#[test]
fn enhanced_lrc_retains_exact_intervals_and_requires_terminal_marker() {
    let lrc =
        "[offset:-120]\n[00:01.00]<00:01.20>Hello <00:01.60>光<00:02.10>\n[00:03]<00:03>Line only";
    let text = parse_lrc(lrc).unwrap();
    assert_eq!(text.offset_ms, -120);
    assert_eq!(text.lines[0].text, "Hello 光");
    assert_eq!(text.lines[1].text, "Line only");
    let timing = enhanced_timeline(lrc, Some(4500)).unwrap();
    assert_eq!(timing.spans.len(), 2);
    assert_eq!(timing.spans[1].end_ms, 2100);
    assert!(enhanced_timeline("[00:01]<00:01>No terminal marker", None).is_none());
}
