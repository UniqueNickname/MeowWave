//! Shared, portable LRCLIB matching, LRC parsing and bounded transport.
#![allow(clippy::enum_variant_names)]

pub mod lrc;
pub mod lrclib;
pub mod provider;
pub mod service;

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

