//! Fixture-testable LRC.RED candidate boundary. No network transport is
//! registered: public endpoint access is not permission for offline or
//! shared storage. See docs/LYRICS.md for the admission requirements.
use super::{
    candidate::{
        text_hash, CandidateMetadata, IdentityEvidence, QualityFlag, TextKind, CANDIDATE_SCHEMA,
    },
    provider::{CachePolicy, LicensePolicy, ProviderCapabilities, ProviderPolicy, ResolvedLyrics},
    ttml::{parse_ttml, TtmlLine},
    LyricsError, LyricsFormat, LyricsQuery,
};

const SOURCE: &str = "lrc_red";

#[derive(Debug, Clone, serde::Deserialize)]
pub struct LrcRedRecording {
    pub isrc: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub version_kind: Option<String>,
}

pub struct LrcRedCandidate {
    pub response: ResolvedLyrics,
    pub annotations: Vec<TtmlLine>,
}

pub fn policy() -> ProviderPolicy {
    ProviderPolicy {
        name: SOURCE.into(),
        enabled: false,
        capabilities: ProviderCapabilities {
            supports_plain: true,
            supports_lrc: true,
            supports_timed_words: true,
            supports_timed_syllables: false,
            search_by_metadata: true,
            search_by_external_id: true,
        },
        cache_policy: CachePolicy::Ttl(0),
        license: LicensePolicy {
            allow_display: false,
            allow_cache: false,
            allow_offline: false,
            allow_commercial: false,
        },
    }
}

fn normal(value: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    value
        .nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn isrc(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 12
        && b[..2].iter().all(u8::is_ascii_alphabetic)
        && b[2..5].iter().all(u8::is_ascii_alphanumeric)
        && b[5..].iter().all(u8::is_ascii_digit)
}

/// Decode an independently observed catalog row and its matching TTML. A
/// requested identifier is explicit: LRCLIB numeric IDs do not become ISRCs.
pub fn decode_candidate(
    query: &LyricsQuery,
    recording: &LrcRedRecording,
    payload: &str,
) -> Result<LrcRedCandidate, LyricsError> {
    let bounded = |value: &str| {
        !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
    };
    if !bounded(&query.title)
        || !bounded(&query.artist)
        || !bounded(&recording.title)
        || !bounded(&recording.artist)
        || !isrc(&recording.isrc)
        || query
            .external_id
            .as_ref()
            .is_some_and(|id| !isrc(id) || !id.eq_ignore_ascii_case(&recording.isrc))
        || normal(&query.title) != normal(&recording.title)
        || normal(&query.artist) != normal(&recording.artist)
        || query
            .duration_ms
            .is_none_or(|d| d == 0 || d.abs_diff(recording.duration_ms) > 2000)
        || recording.duration_ms == 0
        || recording.duration_ms > 86_400_000
        || recording.version_kind.as_deref().unwrap_or("original")
            != query.version_kind.as_deref().unwrap_or("original")
    {
        return Err(LyricsError::LyricsNotFound);
    }
    let parsed = parse_ttml(payload, Some(recording.duration_ms))?;
    let quality_flags = if parsed.timeline.is_some() {
        vec![QualityFlag::WordTiming]
    } else if parsed.display.format == LyricsFormat::Lrc {
        vec![QualityFlag::LineTiming]
    } else {
        Vec::new()
    };
    let identity_evidence = if query.external_id.is_some() {
        vec![
            IdentityEvidence::ProviderRecordingId,
            IdentityEvidence::TitleArtistDuration,
        ]
    } else {
        vec![IdentityEvidence::TitleArtistDuration]
    };
    let metadata = CandidateMetadata {
        schema_revision: CANDIDATE_SCHEMA,
        comparison_revision: super::candidate::COMPARISON_REVISION,
        provider: SOURCE.into(),
        upstream_group: SOURCE.into(),
        external_id: Some(recording.isrc.to_ascii_uppercase()),
        recording_id: None,
        asset_id: None,
        version_kind: recording.version_kind.clone(),
        language: parsed
            .lines
            .iter()
            .find(|line| line.kind == TextKind::Original)
            .and_then(|line| line.language.clone()),
        kind: TextKind::Original,
        text_hash: text_hash(&parsed.display).ok_or(LyricsError::LyricsFormatUnsupported)?,
        timeline: parsed.timeline,
        section_labels: Vec::new(),
        instrumental: None,
        identity_evidence,
        quality_flags,
        rejection: None,
    };
    Ok(LrcRedCandidate {
        response: ResolvedLyrics {
            text: parsed.display,
            original: payload.into(),
            metadata: Some(metadata),
        },
        annotations: parsed.lines,
    })
}

#[cfg(test)]
mod tests;
