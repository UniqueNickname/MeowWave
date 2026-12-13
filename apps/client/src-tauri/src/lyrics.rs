//! LyricsProvider framework (ADR-13, docs/LYRICS.md).
//!
//! Each provider declares its capabilities (plain/LRC, metadata or external
//! ID search) and its cache/licensing rules. The LRC parser and current-line
//! selection live in `lrc`; provider policy lives in `provider`.
//!
//! The LRCLIB adapter (MW-07) lives in `lrclib`; the UI lane is separate.
//! Dead-code allowance is applied at the module level until a command or the
//! UI consumes it.

#![allow(dead_code)]
#![allow(clippy::enum_variant_names)]

mod cache;
pub mod commands;
mod lookup;
mod lrc;
mod lrclib;
mod provider;
pub(crate) mod service;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum LyricsError {
    LyricsUnavailable,
    LyricsNotFound,
    LyricsFormatUnsupported,
    LyricsCacheExpired,
    LyricsLicenseDenied,
    LyricsProviderDisabled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LyricsText {
    pub format: LyricsFormat,
    pub lines: Vec<LyricsLine>,
    pub offset_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LyricsFormat {
    Plain,
    Lrc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LyricsLine {
    pub timestamp_ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LyricsQuery {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    pub external_id: Option<String>,
    #[serde(default)]
    pub version_kind: Option<String>,
}

#[cfg(test)]
mod tests;
