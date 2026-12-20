//! Native-only metadata for a provider's result. The original provider
//! response and the current player's plain/LRC view remain separate.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use super::{LyricsError, LyricsText};

const MAX_TIME_MS: u64 = 86_400_000;
const MAX_SPANS: usize = 8192;
pub(super) const MAX_LINES: usize = 4096;
pub(super) const MAX_TEXT_BYTES: usize = 512 * 1024;
pub const CANDIDATE_SCHEMA: u16 = 1;
pub(super) const COMPARISON_REVISION: u16 = 1;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Granularity {
    Line,
    Word,
    Syllable,
}

#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
pub struct TimedSpan {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
pub struct Timeline {
    pub granularity: Granularity,
    pub spans: Vec<TimedSpan>,
}

impl Timeline {
    pub fn valid(&self, duration_ms: Option<u64>) -> bool {
        let limit = duration_ms.unwrap_or(MAX_TIME_MS).min(MAX_TIME_MS);
        let mut previous_end = 0;
        let mut size = 0_usize;
        !self.spans.is_empty()
            && self.spans.len() <= MAX_SPANS
            && self.spans.iter().all(|span| {
                size = size
                    .saturating_add(span.text.len())
                    .saturating_add(span.reading.as_ref().map_or(0, String::len));
                let valid = span.start_ms >= previous_end
                    && span.start_ms < span.end_ms
                    && span.end_ms <= limit
                    && !span.text.trim().is_empty()
                    && size <= MAX_TEXT_BYTES;
                previous_end = span.end_ms;
                valid
            })
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    Original,
    Translation,
    Romanization,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityEvidence {
    ProviderRecordingId,
    TitleArtistDuration,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityFlag {
    LineTiming,
    WordTiming,
    SyllableTiming,
    DerivedTiming,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectionReason {
    IdentityMismatch,
    UnsupportedFormat,
    InvalidTiming,
    RightsDenied,
}

#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
pub struct CandidateMetadata {
    pub schema_revision: u16,
    pub comparison_revision: u16,
    pub provider: String,
    /// Separate from provider names to avoid counting mirrors as independent.
    pub upstream_group: String,
    pub external_id: Option<String>,
    pub recording_id: Option<String>,
    pub asset_id: Option<String>,
    pub version_kind: Option<String>,
    pub language: Option<String>,
    pub kind: TextKind,
    pub text_hash: String,
    pub timeline: Option<Timeline>,
    pub section_labels: Vec<String>,
    pub instrumental: Option<bool>,
    pub identity_evidence: Vec<IdentityEvidence>,
    pub quality_flags: Vec<QualityFlag>,
    pub rejection: Option<RejectionReason>,
}

impl CandidateMetadata {
    pub(crate) fn lrclib(
        external_id: u64,
        query: &super::LyricsQuery,
        text: &LyricsText,
    ) -> Result<Self, LyricsError> {
        let mut evidence = vec![IdentityEvidence::TitleArtistDuration];
        if query.external_id.is_some() {
            evidence.push(IdentityEvidence::ProviderRecordingId);
        }
        Ok(Self {
            schema_revision: CANDIDATE_SCHEMA,
            comparison_revision: COMPARISON_REVISION,
            provider: "lrclib".into(),
            upstream_group: "lrclib".into(),
            external_id: Some(external_id.to_string()),
            recording_id: None,
            asset_id: None,
            version_kind: query.version_kind.clone(),
            language: None,
            kind: TextKind::Original,
            text_hash: text_hash(text).ok_or(LyricsError::LyricsFormatUnsupported)?,
            timeline: None,
            section_labels: Vec::new(),
            instrumental: None,
            identity_evidence: evidence,
            quality_flags: if text.format == super::LyricsFormat::Lrc {
                vec![QualityFlag::LineTiming]
            } else {
                Vec::new()
            },
            rejection: None,
        })
    }

    pub fn valid(&self, provider: &str, text: &LyricsText, duration_ms: Option<u64>) -> bool {
        self.schema_revision == CANDIDATE_SCHEMA
            && self.comparison_revision == COMPARISON_REVISION
            && self.provider == provider
            && !self.upstream_group.is_empty()
            && self.upstream_group.len() <= 64
            && self.external_id.as_ref().is_none_or(|id| id.len() <= 256)
            && self.recording_id.as_ref().is_none_or(|id| id.len() <= 64)
            && self.asset_id.as_ref().is_none_or(|id| id.len() <= 128)
            && self
                .version_kind
                .as_ref()
                .is_none_or(|kind| kind.len() <= 128)
            && self.language.as_ref().is_none_or(|value| value.len() <= 64)
            && self.section_labels.len() <= 128
            && self.section_labels.iter().all(|label| label.len() <= 256)
            && self.identity_evidence.len() <= 16
            && self.quality_flags.len() <= 16
            && self.rejection.is_none()
            && self.timeline.as_ref().is_none_or(|t| t.valid(duration_ms))
            && text_hash(text).as_deref() == Some(self.text_hash.as_str())
    }
}

// Read optional enrichment independently so a newer or unrecognized
// candidate schema does not make the original cached lyrics inaccessible.
pub fn deserialize_optional<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<CandidateMetadata>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

pub(super) fn text_hash(text: &LyricsText) -> Option<String> {
    use std::fmt::Write as _;
    if text.lines.len() > MAX_LINES {
        return None;
    }
    let mut hasher = Sha256::new();
    let mut size = 0_usize;
    let mut rendered = false;
    let mut space = false;
    for line in &text.lines {
        size = size.checked_add(line.text.len())?;
        if size > MAX_TEXT_BYTES {
            return None;
        }
        for ch in line.text.nfkc().flat_map(char::to_lowercase) {
            if ch.is_whitespace() {
                space = rendered;
                continue;
            }
            if space {
                hasher.update(b" ");
                space = false;
            }
            let mut bytes = [0_u8; 4];
            hasher.update(ch.encode_utf8(&mut bytes).as_bytes());
            rendered = true;
        }
        space = rendered;
    }
    if !rendered {
        return None;
    }
    let mut output = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(output, "{byte:02x}").ok()?;
    }
    Some(output)
}

#[cfg(test)]
mod tests;
