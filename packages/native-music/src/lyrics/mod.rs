//! Shared, portable LRCLIB matching, LRC parsing and bounded transport.
#![allow(clippy::enum_variant_names)]

pub mod candidate;
pub mod lrc;
pub mod lrc_red;
pub mod lrclib;
pub mod presentation;
pub mod provider;
pub mod service;
pub mod tournament;
pub mod ttml;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LyricsError {
    LyricsUnavailable,
    LyricsNotFound,
    LyricsFormatUnsupported,
    LyricsCacheExpired,
    LyricsLicenseDenied,
    LyricsProviderDisabled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricsText {
    pub format: LyricsFormat,
    pub lines: Vec<LyricsLine>,
    pub offset_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsFormat {
    Plain,
    Lrc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricsLine {
    pub timestamp_ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsQuery {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    pub external_id: Option<String>,
    #[serde(default)]
    pub version_kind: Option<String>,
}

/// Portable sidecar exchanged directly between an authorized Storage and a
/// native client. The Server registry never receives this payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredLyrics {
    pub recording_id: String,
    pub asset_id: String,
    pub provider: String,
    pub query: LyricsQuery,
    pub format: LyricsFormat,
    pub original: String,
    pub checked_at: i64,
    #[serde(
        default,
        deserialize_with = "candidate::deserialize_optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub metadata: Option<candidate::CandidateMetadata>,
}

impl StoredLyrics {
    pub fn format_name(&self) -> &'static str {
        match self.format {
            LyricsFormat::Lrc => "lrc",
            LyricsFormat::Plain => "plain",
        }
    }

    pub fn original_text(&self) -> Option<(&'static str, String)> {
        let value: serde_json::Value = serde_json::from_str(&self.original).ok()?;
        let (extension, key) = match self.format {
            LyricsFormat::Lrc => ("lrc", "syncedLyrics"),
            LyricsFormat::Plain => ("txt", "plainLyrics"),
        };
        let text = value[key].as_str()?;
        (!text.trim().is_empty()).then(|| (extension, text.to_owned()))
    }
}
