use serde_json::{json, Map, Value};

use super::{
    input::{hash_bytes, Input},
    queue::Aligned,
};
use crate::lyrics::LyricsFormat;

pub(super) fn candidate(input: &Input, result: &Aligned) -> Option<Value> {
    if !(0.0..=1.0).contains(&result.coverage)
        || !(0.0..=1.0).contains(&result.confidence)
        || result.lines.is_empty()
        || result.lines.len() > input.text.lines.len()
    {
        return None;
    }
    let mut text = input.text.clone();
    text.format = LyricsFormat::Lrc;
    text.offset_ms = 0;
    for line in &mut text.lines {
        line.timestamp_ms = None;
    }
    let mut markers = Map::new();
    let mut previous_time = 0;
    let mut previous_index = None;
    for row in &result.lines {
        if previous_index.is_some_and(|index| row.index <= index)
            || row.start_ms < previous_time
            || row.end_ms <= row.start_ms
            || row.end_ms > input.duration
        {
            return None;
        }
        let line = text.lines.get_mut(row.index)?;
        if line.text.trim().is_empty() || row.words.is_empty() {
            return None;
        }
        let mut boundaries = vec![0];
        let mut units = 0;
        for c in line.text.chars() {
            units += c.len_utf16();
            boundaries.push(units);
        }
        let mut previous_word_end = row.start_ms;
        let mut previous_char_end = 0;
        for word in &row.words {
            if word.start_ms < previous_word_end
                || word.end_ms <= word.start_ms
                || word.end_ms > row.end_ms
                || word.from < previous_char_end
                || word.from >= word.to
                || boundaries.binary_search(&word.from).is_err()
                || boundaries.binary_search(&word.to).is_err()
            {
                return None;
            }
            previous_char_end = word.to;
            previous_word_end = word.end_ms;
        }
        line.timestamp_ms = Some(row.start_ms);
        markers.insert(
            row.index.to_string(),
            json!({ "end_ms": row.end_ms, "words": row.words }),
        );
        previous_index = Some(row.index);
        previous_time = row.end_ms;
    }
    let proof =
        serde_json::to_vec(&(&input.job.source_hash, &input.job.audio_hash, result)).ok()?;
    Some(json!({
        "id": format!("local_alignment:{}", hash_bytes(&proof)),
        "source": "local_alignment", "language": result.engine.starts_with("pocketsphinx-").then_some("en-US"), "sync": "word", "cached": true,
        "text": text, "presentation": { "rows": markers }
    }))
}

#[cfg(test)]
mod tests {
    use super::super::queue::{AlignedLine, AlignedWord, JobInput};
    use super::*;
    use crate::lyrics::{LyricsQuery, LyricsText};
    use meowwave_native_music::lyrics::LyricsLine;
    use uuid::Uuid;

    fn sample() -> (Input, Aligned) {
        let text = LyricsText {
            format: LyricsFormat::Plain,
            offset_ms: -100,
            lines: vec![LyricsLine {
                timestamp_ms: None,
                text: "🎶 star".into(),
            }],
        };
        let input = Input {
            job: JobInput {
                recording_id: Uuid::new_v4(),
                query: LyricsQuery {
                    title: "Synthetic".into(),
                    artist: "Fixture".into(),
                    album: None,
                    duration_ms: Some(3000),
                    external_id: None,
                    version_kind: None,
                },
                source_hash: "a".repeat(64),
                audio_hash: "b".repeat(64),
            },
            text,
            path: "audio.wav".into(),
            duration: 3000,
        };
        let result = Aligned {
            engine: "pocketsphinx-5.0.4-en-us".into(),
            confidence: 0.89,
            coverage: 0.91,
            lines: vec![AlignedLine {
                index: 0,
                start_ms: 400,
                end_ms: 1750,
                words: vec![AlignedWord {
                    from: 3,
                    to: 7,
                    start_ms: 400,
                    end_ms: 1750,
                }],
            }],
        };
        (input, result)
    }

    #[test]
    fn publishes_independent_candidate_and_rejects_invalid_utf16_or_audio_bound() {
        let (input, mut result) = sample();
        let rendered = candidate(&input, &result).unwrap();
        assert_eq!(rendered["text"]["lines"][0]["timestamp_ms"], 400);
        assert_eq!(rendered["text"]["offset_ms"], 0);
        assert_eq!(input.text.lines[0].timestamp_ms, None);
        assert_eq!(input.text.offset_ms, -100);
        result.lines[0].words[0].from = 1; // Splits a UTF-16 surrogate pair.
        assert!(candidate(&input, &result).is_none());
        result.lines[0].words[0].from = 3;
        result.lines[0].end_ms = 4000;
        assert!(candidate(&input, &result).is_none());
    }
}
