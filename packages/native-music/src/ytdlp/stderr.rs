//! Safe classification of extractor failures, without persisting raw output.
use std::io::{Read, Seek, SeekFrom};

use super::{MusicError, STDERR_LIMIT};

// Report only fixed categories: raw extractor errors can contain signed URLs.
pub(super) fn stderr_category(bytes: &[u8]) -> &'static str {
    let message = String::from_utf8_lossy(bytes).to_lowercase();
    if message.contains("sign in") || message.contains("login required") {
        "authentication required"
    } else if message.contains("requested format is not available")
        || message.contains("no video formats found")
        || message.contains("no audio formats found")
    {
        "requested audio format unavailable"
    } else if message.contains("http error 429") {
        "HTTP 429 (rate limited)"
    } else if message.contains("http error 403") {
        "HTTP 403 (access forbidden)"
    } else if message.contains("http error 404") {
        "HTTP 404 (not found)"
    } else if message.contains("timed out") {
        "network timeout"
    } else if message.contains("certificate") {
        "TLS certificate error"
    } else if message.contains("unsupported url") {
        "unsupported extractor URL"
    } else if message.contains("not available in your country")
        || message.contains("geo restricted")
        || message.contains("geo restriction")
    {
        "geographically unavailable"
    } else if message.contains("preview") && message.contains("only") {
        "preview only"
    } else if message.contains("drm protected") {
        "DRM protected"
    } else if message.contains("unable to extract") {
        "extractor metadata parsing failed"
    } else if message.contains("unable to download") {
        "provider request failed"
    } else if message.contains("no such option") || message.contains("unrecognized arguments") {
        "unsupported yt-dlp argument"
    } else {
        "extractor failed (unclassified)"
    }
}

pub(super) fn report_stderr(stderr: &mut std::fs::File) -> MusicError {
    let mut bytes = Vec::new();
    if stderr.seek(SeekFrom::Start(0)).is_ok()
        && stderr.take(STDERR_LIMIT).read_to_end(&mut bytes).is_ok()
    {
        let category = stderr_category(&bytes);
        eprintln!("meowwave: yt-dlp: {category}");
        crate::search_trace::event(
            "extractor_error",
            || serde_json::json!({"category": category}),
        );
        return match category {
            "authentication required" => MusicError::ProviderAuthenticationRequired,
            "HTTP 429 (rate limited)" | "network timeout" => MusicError::ProviderTimeout,
            "HTTP 403 (access forbidden)"
            | "geographically unavailable"
            | "preview only"
            | "DRM protected" => MusicError::ProviderUnavailable,
            _ => MusicError::ProviderFailed,
        };
    }
    MusicError::ProviderFailed
}
