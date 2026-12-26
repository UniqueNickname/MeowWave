//! Safe categorical diagnostics; never serialize request/response data or error strings.
use crate::{search_trace, MusicError};
use serde_json::json;

pub(super) fn error(phase: &'static str, reason: &'static str, error: MusicError) -> MusicError {
    search_trace::event("monochrome_failure", || {
        json!({
            "phase": phase, "reason": reason, "error": error,
        })
    });
    error
}

pub(super) fn failure(phase: &'static str, reason: &'static str) -> MusicError {
    error(phase, reason, MusicError::ProviderFailed)
}

pub(super) fn http(phase: &'static str, status: reqwest::StatusCode) {
    search_trace::event("monochrome_http_response", || {
        json!({
            "phase": phase, "status": status.as_u16(),
        })
    });
}

pub(super) fn transport(phase: &'static str, problem: &reqwest::Error) -> MusicError {
    let reason = if problem.is_timeout() {
        "timeout"
    } else if problem.is_connect() {
        "connect_failed"
    } else if problem.is_redirect() {
        "redirect_rejected"
    } else if problem.is_decode() {
        "decode_failed"
    } else if problem.is_body() {
        "body_read_failed"
    } else {
        "transport_failed"
    };
    failure(phase, reason)
}

pub(super) fn io(phase: &'static str, problem: &std::io::Error) -> MusicError {
    search_trace::event("monochrome_local_io_failure", || {
        json!({
            "phase": phase, "kind": format!("{:?}", problem.kind()),
        })
    });
    MusicError::ProviderFailed
}

pub(super) fn attempt(attempt: u32, phase: &'static str, error: Option<MusicError>) {
    search_trace::event("monochrome_attempt_finished", || {
        json!({
            "attempt": attempt, "phase": phase, "error": error,
        })
    });
}
