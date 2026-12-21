//! A sparse, exact rendering projection. No alignment, translation or word
//! timestamps are synthesized when a source only provides display text.
use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use super::{
    candidate::{TextKind, Timeline},
    ttml::ParsedTtml,
    LyricsFormat, LyricsText,
};

#[derive(Debug, Clone, Default, Serialize)]
pub struct Presentation {
    pub rows: BTreeMap<usize, Row>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Row {
    #[serde(skip_serializing_if = "Option::is_none")]
    end_ms: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    words: Vec<Word>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    annotations: Vec<Annotation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sections: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct Word {
    start_ms: u64,
    end_ms: u64,
    from: usize,
    to: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct Annotation {
    kind: TextKind,
    language: Option<String>,
    text: String,
}

impl Presentation {
    pub fn new(
        text: &LyricsText,
        timeline: Option<&Timeline>,
        alternate: Option<&ParsedTtml>,
    ) -> Self {
        let mut result = Self::default();
        if let Some(ttml) = alternate.filter(|ttml| &ttml.display == text) {
            result.add_ttml(ttml);
        }
        if text.format == LyricsFormat::Lrc {
            if let Some(timing) = timeline.filter(|timing| timing.valid(None)) {
                result.add_words(text, timing);
            }
        }
        result
    }

    pub fn has_words(&self) -> bool {
        self.rows.values().any(|row| !row.words.is_empty())
    }

    fn add_ttml(&mut self, ttml: &ParsedTtml) {
        // An exact unique start can join a parallel paragraph. An inline
        // annotation carries its explicit parent, even with tied timestamps.
        let mut by_start = HashMap::new();
        for (index, line) in ttml
            .lines
            .iter()
            .filter(|line| line.kind == TextKind::Original)
            .enumerate()
        {
            if let Some(at) = line.start_ms {
                by_start
                    .entry(at)
                    .and_modify(|row| *row = None)
                    .or_insert(Some(index));
            }
            if ttml.display.format == LyricsFormat::Lrc {
                if let Some(end) = line.end_ms {
                    self.rows.entry(index).or_default().end_ms = Some(end);
                }
            }
        }
        for line in ttml
            .lines
            .iter()
            .filter(|line| line.kind != TextKind::Original)
        {
            let index = line.original_index.or_else(|| {
                line.start_ms
                    .and_then(|at| by_start.get(&at).copied().flatten())
            });
            if let Some(index) = index.filter(|index| *index < ttml.display.lines.len()) {
                self.rows
                    .entry(index)
                    .or_default()
                    .annotations
                    .push(Annotation {
                        kind: line.kind,
                        language: line.language.clone(),
                        text: line.text.clone(),
                    });
            }
        }
        for (index, label) in &ttml.sections {
            if *index < ttml.display.lines.len() {
                self.rows
                    .entry(*index)
                    .or_default()
                    .sections
                    .push(label.clone());
            }
        }
    }

    fn add_words(&mut self, text: &LyricsText, timing: &Timeline) {
        for (index, line) in text.lines.iter().enumerate() {
            let Some(start) = line.timestamp_ms else {
                continue;
            };
            let next = text.lines.get(index + 1).and_then(|line| line.timestamp_ms);
            let end = self.rows.get(&index).and_then(|row| row.end_ms);
            let boundary = next.into_iter().chain(end).min().unwrap_or(u64::MAX);
            let first = timing.spans.partition_point(|span| span.start_ms < start);
            let mut rest = line.text.as_str();
            let mut units = 0;
            let mut words = Vec::new();
            for span in timing.spans[first..]
                .iter()
                .take_while(|span| span.start_ms < boundary)
            {
                if span.end_ms > boundary {
                    words.clear();
                    break;
                }
                let trimmed = rest.trim_start();
                units += rest[..rest.len() - trimmed.len()].encode_utf16().count();
                let Some(after) = trimmed.strip_prefix(&span.text) else {
                    words.clear();
                    break;
                };
                let from = units;
                units += span.text.encode_utf16().count();
                words.push(Word {
                    start_ms: span.start_ms,
                    end_ms: span.end_ms,
                    from,
                    to: units,
                    reading: span.reading.clone(),
                });
                rest = after;
            }
            if !words.is_empty() && rest.trim().is_empty() {
                self.rows.entry(index).or_default().words = words;
            }
        }
    }
}
