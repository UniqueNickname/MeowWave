//! Verified IPC views only; original payloads stay on the native side.
use std::fmt::Write as _;

use meowwave_native_music::lyrics::{
    candidate::Granularity, presentation::Presentation, provider::ResolvedLyrics, tournament, ttml,
    LyricsFormat,
};
use sha2::{Digest, Sha256};

use super::*;

#[derive(Debug, Clone, Serialize)]
pub(in crate::lyrics) struct Variant {
    id: String,
    source: &'static str,
    language: Option<String>,
    sync: Sync,
    cached: bool,
    text: LyricsText,
    #[serde(skip_serializing_if = "Option::is_none")]
    presentation: Option<Presentation>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Sync {
    Plain,
    Line,
    Word,
    Syllable,
}

impl Variant {
    pub(in crate::lyrics) fn new(
        source: &'static str,
        resolved: ResolvedLyrics,
        cached: bool,
        invalid_timing: bool,
        query: &LyricsQuery,
    ) -> Self {
        let metadata = resolved
            .metadata
            .as_ref()
            .filter(|candidate| candidate.valid(source, &resolved.text, query.duration_ms));
        let timeline = metadata.and_then(|candidate| candidate.timeline.as_ref());
        let advanced = if invalid_timing {
            None
        } else {
            let ttml = (source == "lrc_red")
                .then(|| ttml::parse_ttml(&resolved.original, query.duration_ms).ok())
                .flatten();
            let value = Presentation::new(&resolved.text, timeline, ttml.as_ref());
            (!value.rows.is_empty()).then_some(value)
        };
        let sync = if invalid_timing || resolved.text.format == LyricsFormat::Plain {
            Sync::Plain
        } else {
            match timeline
                .filter(|_| advanced.as_ref().is_some_and(|value| value.has_words()))
                .map(|value| value.granularity)
            {
                Some(Granularity::Word) => Sync::Word,
                Some(Granularity::Syllable) => Sync::Syllable,
                _ => Sync::Line,
            }
        };
        let language = metadata.and_then(|candidate| candidate.language.clone());
        let text = if invalid_timing {
            tournament::without_invalid_timing(resolved.text)
        } else {
            resolved.text
        };
        // Exact rendered variant (including timing), not cache or session status.
        let mut digest = Sha256::new();
        digest.update(source.as_bytes());
        digest.update([0]);
        digest.update(serde_json::to_vec(&(&language, &sync, &text)).unwrap_or_default());
        // Old plain/line variant IDs stay stable when they carry no enrichment.
        if let Some(value) = &advanced {
            digest.update(serde_json::to_vec(value).unwrap_or_default());
        }
        let mut id = format!("{source}:");
        for byte in digest.finalize() {
            let _ = write!(id, "{byte:02x}");
        }
        Self {
            id,
            source,
            language,
            sync,
            cached,
            text,
            presentation: advanced,
        }
    }
    #[cfg(windows)]
    pub(in crate::lyrics) fn original_for_edit(self, exact_id: &str) -> Option<LyricsText> {
        (self.source == "lrclib" && self.id == exact_id).then_some(self.text)
    }

}

#[derive(Debug, Clone)]
pub(super) struct Selection {
    automatic: Variant,
    alternatives: Vec<Variant>,
}

impl Selection {
    pub(super) fn new(automatic: Variant, others: impl IntoIterator<Item = Variant>) -> Self {
        let mut alternatives: Vec<Variant> = Vec::new();
        for option in others {
            if option.id != automatic.id && !alternatives.iter().any(|known| known.id == option.id)
            {
                alternatives.push(option);
            }
        }
        Self {
            automatic,
            alternatives,
        }
    }

    pub(super) fn response(self) -> NativeLyricsResponse {
        let winner = &self.automatic;
        NativeLyricsResponse {
            text: Some(winner.text.clone()),
            provider: (winner.source == "lrc_red").then_some("lrc_red"),
            cached: winner.cached,
            error: None,
            automatic_id: Some(winner.id.clone()),
            variants: std::iter::once(self.automatic)
                .chain(self.alternatives)
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::lyrics::LyricsLine;

    #[test]
    fn ids_distinguish_sources_and_timing_without_using_the_cache_flag() {
        let query = LyricsQuery {
            title: "Fixture".into(),
            artist: "Artist".into(),
            album: None,
            duration_ms: Some(10_000),
            external_id: None,
            version_kind: None,
        };
        let candidate = |timestamp| ResolvedLyrics {
            text: LyricsText {
                format: LyricsFormat::Lrc,
                lines: vec![LyricsLine {
                    timestamp_ms: Some(timestamp),
                    text: "Fixture line".into(),
                }],
                offset_ms: 0,
            },
            original: "private fixture provider payload".into(),
            metadata: None,
        };
        let a = Variant::new("lrclib", candidate(100), false, false, &query);
        let saved = Variant::new("lrclib", candidate(100), true, false, &query);
        let red = Variant::new("lrc_red", candidate(100), false, false, &query);
        let other_timing = Variant::new("lrclib", candidate(200), true, false, &query);
        assert_eq!(a.id, saved.id);
        assert_ne!(a.id, red.id);
        assert_ne!(a.id, other_timing.id);
        let response = Selection::new(a, [saved, red, other_timing]).response();
        assert_eq!(response.variants.len(), 3);
        assert!(!serde_json::to_string(&response)
            .unwrap()
            .contains("private fixture provider payload"));
    }
}
