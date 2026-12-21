use super::*;
use crate::lyrics::{LyricsFormat, LyricsLine};

#[test]
fn comparison_preserves_display_and_unicode() {
    let text = |pattern: &str| LyricsText {
        format: LyricsFormat::Plain,
        offset_ms: 0,
        lines: vec![LyricsLine {
            timestamp_ms: None,
            text: pattern.into(),
        }],
    };
    let a = text("　Ｆｏｏ　 Café  世界");
    assert_eq!(text_hash(&a), text_hash(&text("foo cafe\u{301} 世界")));
    assert_ne!(text_hash(&a), text_hash(&text("foo cafe 世界")));
    assert_eq!(a.lines[0].text, "　Ｆｏｏ　 Café  世界");
}

#[test]
fn timing_rejects_reversed_overlapping_out_of_range_and_unknown_data() {
    let cue = |start_ms, end_ms| TimedSpan {
        start_ms,
        end_ms,
        text: "歌".into(),
        reading: None,
    };
    let ok = Timeline {
        granularity: Granularity::Syllable,
        spans: vec![cue(0, 12), cue(12, 18)],
    };
    assert!(ok.valid(Some(18)));
    assert!(!ok.valid(Some(17)));
    for bad in [
        vec![cue(12, 0)],
        vec![cue(0, 14), cue(12, 18)],
        vec![cue(1, MAX_TIME_MS + 1)],
    ] {
        assert!(!Timeline {
            spans: bad,
            ..ok.clone()
        }
        .valid(None));
    }
    assert!(serde_json::from_str::<Timeline>(r#"{"granularity":"unknown","spans":[]}"#).is_err());
    assert!(!Timeline {
        spans: vec![cue(0, 1); MAX_SPANS + 1],
        ..ok
    }
    .valid(None));
}

#[test]
fn older_lyrics_payload_keeps_its_original_lines_and_offset() {
    let json =
        r#"{"format":"lrc","lines":[{"timestamp_ms":15,"text":"fixture"}],"offset_ms":-300}"#;
    let stored: LyricsText = serde_json::from_str(json).unwrap();
    assert_eq!(stored.offset_ms, -300);
    assert_eq!(stored.lines[0].text, "fixture");
    assert!(text_hash(&stored).is_some());
}

#[test]
fn expanded_lrc_is_bounded_without_changing_equal_timestamp_order() {
    use crate::lyrics::lrc::parse_lrc;
    let data = format!("{}{}", "[00:01.00]".repeat(4090), "x".repeat(256));
    assert!(parse_lrc(&data).is_none());
    let normal = parse_lrc("[00:01.00]first\n[00:01.00]second").unwrap();
    assert_eq!(normal.lines[0].text, "first");
    assert_eq!(normal.lines[1].text, "second");
}
