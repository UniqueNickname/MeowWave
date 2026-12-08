//! LyricsProvider framework (ADR-13, docs/LYRICS.md).
//!
//! Each provider declares its capabilities (plain/LRC, metadata or external
//! ID search) and its cache/licensing rules. The LRC parser and current-line
//! selection live in `lrc`; provider policy lives in `provider`.
//!
//! The module is not yet wired into the Tauri app (no UI, no LRCLIB adapter —
//! those are separate tasks MW-07 and the UI lane), so dead-code allowance is
//! applied at the module level until a command or adapter consumes it.

#![allow(dead_code)]
#![allow(clippy::enum_variant_names)]

mod lrc;
mod provider;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum LyricsError {
    LyricsUnavailable,
    LyricsFormatUnsupported,
    LyricsCacheExpired,
    LyricsLicenseDenied,
    LyricsProviderDisabled,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct LyricsText {
    pub format: LyricsFormat,
    pub lines: Vec<LyricsLine>,
    pub offset_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LyricsFormat {
    Plain,
    Lrc,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct LyricsLine {
    pub timestamp_ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct LyricsQuery {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    pub external_id: Option<String>,
}

#[cfg(test)]
mod tests;