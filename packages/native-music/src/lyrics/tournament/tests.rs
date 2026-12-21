use super::*;
use crate::lyrics::{
    candidate::{text_hash, CandidateMetadata, TextKind, TimedSpan, Timeline},
    LyricsLine,
};

fn query() -> LyricsQuery {
    LyricsQuery {
        title: "Fixture".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: Some(10_000),
        external_id: None,
        version_kind: None,
    }
}

fn candidate(
    provider: &str,
    upstream: &str,
    lyrics: &str,
    timestamps: Option<[u64; 2]>,
) -> ResolvedLyrics {
    let text = LyricsText {
        format: if timestamps.is_some() {
            LyricsFormat::Lrc
        } else {
            LyricsFormat::Plain
        },
        offset_ms: 0,
        lines: lyrics
            .split('|')
            .enumerate()
            .map(|(i, text)| LyricsLine {
                timestamp_ms: timestamps.map(|times| times[i]),
                text: text.to_owned(),
            })
            .collect(),
    };
    let mut metadata = CandidateMetadata::lrclib(1, &query(), &text).unwrap();
    metadata.provider = provider.into();
    metadata.upstream_group = upstream.into();
    ResolvedLyrics {
        text,
        original: lyrics.into(),
        metadata: Some(metadata),
    }
}

fn input<'a>(provider: &'static str, priority: u8, value: &'a ResolvedLyrics) -> Input<'a> {
    Input {
        provider,
        priority,
        resolved: value,
    }
}

#[test]
fn quality_beats_priority_and_same_quality_respects_priority() {
    let a = candidate("lrclib", "one", "Soft rain|Tiny river", Some([100, 900]));
    let mut b = candidate("lrc_red", "two", "Soft rain|Tiny river", Some([100, 900]));
    let q = query();
    assert_eq!(
        select(&[input("lrclib", 0, &a), input("lrc_red", 1, &b)], &q).index,
        Some(0)
    );
    assert_eq!(
        select(&[input("lrclib", 2, &a), input("lrc_red", 1, &b)], &q).index,
        Some(1)
    );
    let timeline = Timeline {
        granularity: Granularity::Word,
        spans: ["Soft", "rain", "Tiny", "river"]
            .into_iter()
            .enumerate()
            .map(|(i, word)| TimedSpan {
                start_ms: i as u64 * 300,
                end_ms: i as u64 * 300 + 200,
                text: word.into(),
                reading: None,
            })
            .collect(),
    };
    b.metadata.as_mut().unwrap().timeline = Some(timeline);
    assert_eq!(
        select(&[input("lrclib", 0, &a), input("lrc_red", 1, &b)], &q).index,
        Some(1)
    );
    b.metadata
        .as_mut()
        .unwrap()
        .timeline
        .as_mut()
        .unwrap()
        .spans[0]
        .end_ms = 20_000;
    assert_eq!(
        select(&[input("lrclib", 0, &a), input("lrc_red", 1, &b)], &q).index,
        Some(0)
    );
}

#[test]
fn trims_bad_timing_without_overwriting_original_and_rejects_wrong_version() {
    let mut a = candidate("lrclib", "one", "Soft rain|Tiny river", Some([100, 10_200]));
    let mut b = candidate(
        "lrc_red",
        "two",
        "Bright lake|Rain follows",
        Some([100, 900]),
    );
    b.metadata.as_mut().unwrap().version_kind = Some("live".into());
    let decision = select(&[input("lrclib", 0, &a), input("lrc_red", 1, &b)], &query());
    assert_eq!(decision.index, Some(0));
    assert_eq!(decision.invalid_timing, vec![0]);
    assert_eq!(decision.rejected, vec![(1, Rejection::Identity)]);
    let plain = without_invalid_timing(a.text.clone());
    assert_eq!(plain.lines[0].timestamp_ms, None);
    assert_eq!(a.text.lines[0].timestamp_ms, Some(100));
    assert_eq!(a.original, "Soft rain|Tiny river");
    a.metadata.as_mut().unwrap().kind = TextKind::Translation;
    assert_eq!(select(&[input("lrclib", 0, &a)], &query()).index, None);
}

#[test]
fn consensus_deduplicates_upstreams_and_preserves_repeats_and_unicode() {
    let a = candidate("lrclib", "same", "SOFT rain|Tiny river", None);
    let b = candidate("mirror", "same", "Ｓｏｆｔ rain|Tiny river", None);
    let c = candidate(
        "lrc_red",
        "independent",
        "Different words|Other words",
        Some([100, 900]),
    );
    let q = query();
    let round = [
        input("lrclib", 0, &a),
        input("mirror", 1, &b),
        input("lrc_red", 2, &c),
    ];
    assert_eq!(select(&round, &q).index, Some(2));
    let d = candidate("other", "fourth", "Soft rain!|Tiny river", None);
    let round = [
        input("lrclib", 0, &a),
        input("mirror", 1, &b),
        input("lrc_red", 2, &c),
        input("other", 3, &d),
    ];
    assert_eq!(select(&round, &q).index, Some(0));
    let repeat = candidate("other", "fourth", "Soft rain|Soft rain", None);
    assert_ne!(text_hash(&a.text), text_hash(&repeat.text));
}

#[test]
fn a_false_instrumental_candidate_does_not_erase_an_independent_text() {
    let mut a = candidate("lrclib", "one", "Soft rain|Tiny river", Some([100, 900]));
    a.metadata.as_mut().unwrap().instrumental = Some(true);
    let b = candidate("lrc_red", "two", "Soft rain|Tiny river", None);
    let decision = select(&[input("lrclib", 0, &a), input("lrc_red", 1, &b)], &query());
    assert_eq!(decision.index, Some(1));
    assert_eq!(decision.rejected, vec![(0, Rejection::Instrumental)]);
}
