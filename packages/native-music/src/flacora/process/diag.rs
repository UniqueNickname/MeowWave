//! Safe extension diagnostics. Use only static labels and counts; raw text is
//! never written to logs, even when a helper emits a stack trace or a URL.
use super::Extension;
use crate::{search_trace, MusicError};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize)]
pub(super) struct PipeSummary {
    pub(super) bytes: usize,
    pub(super) non_protocol_lines: usize,
    pub(super) invalid_protocol_lines: usize,
    pub(super) dropped_events: usize,
    pub(super) event_types: BTreeMap<&'static str, usize>,
    pub(super) log_levels: BTreeMap<&'static str, usize>,
    pub(super) last_event_types: Vec<&'static str>,
    pub(super) diagnostic_hints: BTreeSet<&'static str>,
}

#[derive(Default)]
pub(super) struct PipeOutput {
    pub(super) events: Vec<Value>,
    pub(super) summary: PipeSummary,
}

fn event_kind(event: &Value) -> &'static str {
    match event["event"].as_str() {
        Some("catalog") => "catalog",
        Some("recording") => "recording",
        Some("track") => "track",
        Some("links") => "links",
        Some("saved") => "saved",
        Some("error") => "error",
        Some("warning") => "warning",
        Some("progress") => "progress",
        Some("log") => "log",
        Some("status") => "status",
        Some("start" | "started") => "started",
        Some("finish" | "finished" | "complete" | "completed") => "finished",
        Some("result") => "result",
        _ => "other",
    }
}

// These are hints, not proof: extension output is untrusted. We never
// expose unmatched content, executable paths, arguments, or stack traces.
fn classify(text: &str, hints: &mut BTreeSet<&'static str>) {
    let line = text.to_ascii_lowercase();
    for (label, patterns) in [
        (
            "missing_dependency",
            &["modulenotfounderror", "importerror", "no module named"][..],
        ),
        (
            "missing_file_or_executable",
            &[
                "filenotfounderror",
                "no such file or directory",
                "not recognized as an internal or external command",
            ][..],
        ),
        (
            "permission_denied",
            &["permissionerror", "permission denied", "access is denied"][..],
        ),
        (
            "timeout",
            &["timeouterror", "readtimeout", "connecttimeout", "timed out"][..],
        ),
        (
            "network_failed",
            &[
                "connectionerror",
                "connectionrefusederror",
                "connection reset",
                "connection refused",
                "name resolution",
                "getaddrinfo failed",
            ][..],
        ),
        (
            "authentication_required",
            &[
                "401 client error",
                "http error 401",
                "authentication required",
                "unauthorized",
            ][..],
        ),
        ("forbidden", &["403 client error", "http error 403"][..]),
        (
            "rate_limited",
            &["429 client error", "http error 429", "too many requests"][..],
        ),
        (
            "service_unavailable",
            &["503 server error", "http error 503", "service unavailable"][..],
        ),
        (
            "upstream_command_failed",
            &[
                "returned non-zero exit status",
                "command failed with exit code",
            ][..],
        ),
        (
            "runtime_exception",
            &[
                "traceback (most recent call last)",
                "uncaught exception",
                "runtimeerror",
            ][..],
        ),
    ] {
        if patterns.iter().any(|pattern| line.contains(*pattern)) {
            hints.insert(label);
        }
    }
}

impl PipeOutput {
    pub(super) fn parse(bytes: &[u8]) -> Self {
        let mut output = Self::default();
        output.summary.bytes = bytes.len();
        for line in String::from_utf8_lossy(bytes).lines() {
            if let Some(raw) = line.strip_prefix("@flacora ") {
                if let Ok(event) = serde_json::from_str::<Value>(raw) {
                    if output.events.len() >= 4096 {
                        output.summary.dropped_events += 1;
                        continue;
                    }
                    let kind = event_kind(&event);
                    *output.summary.event_types.entry(kind).or_default() += 1;
                    if output.summary.last_event_types.len() == 8 {
                        output.summary.last_event_types.remove(0);
                    }
                    output.summary.last_event_types.push(kind);
                    if let Some(level) = event["level"].as_str() {
                        let level = match level {
                            "error" => "error",
                            "warn" | "warning" => "warning",
                            "info" => "info",
                            "debug" => "debug",
                            _ => "other",
                        };
                        *output.summary.log_levels.entry(level).or_default() += 1;
                    }
                    if let Some(message) = event["message"].as_str() {
                        classify(message, &mut output.summary.diagnostic_hints);
                    }
                    output.events.push(event);
                } else {
                    output.summary.invalid_protocol_lines += 1;
                }
            } else if !line.trim().is_empty() {
                output.summary.non_protocol_lines += 1;
                classify(line, &mut output.summary.diagnostic_hints);
            }
        }
        output
    }
}

pub(super) fn process_failure(ext: &Extension, phase: &'static str, reason: &'static str) {
    search_trace::event("flacora_process_failure", || {
        json!({
            "extension": ext.id(), "phase": phase, "reason": reason,
        })
    });
}

pub(super) fn local_failure(
    ext: &Extension,
    phase: &'static str,
    error: &std::io::Error,
) -> MusicError {
    search_trace::event("flacora_process_failure", || {
        json!({
            "extension": ext.id(), "phase": phase, "reason": "local_io",
            "io_kind": format!("{:?}", error.kind()),
        })
    });
    MusicError::ProviderFailed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_are_categorical_even_if_extension_prints_secrets() {
        let raw = br#"@flacora {"event":"log","message":"ModuleNotFoundError: private-token https://secret.invalid"}
@flacora {"event":"progress","message":"private-token","path":"/private/path"}
@flacora {"event":"private-token"}
@flacora invalid-private-token
Traceback (most recent call last):
FileNotFoundError: /private/path
HTTP Error 403: https://secret.invalid/private-token
"#;
        let output = PipeOutput::parse(raw);
        assert_eq!(output.events.len(), 3);
        assert_eq!(output.summary.non_protocol_lines, 3);
        assert_eq!(output.summary.invalid_protocol_lines, 1);
        assert_eq!(
            output.summary.last_event_types,
            ["log", "progress", "other"]
        );
        assert_eq!(
            output.summary.diagnostic_hints,
            BTreeSet::from([
                "missing_dependency",
                "missing_file_or_executable",
                "forbidden",
                "runtime_exception"
            ])
        );
        let serialized = serde_json::to_string(&output.summary).unwrap();
        for secret in [
            "private-token",
            "secret.invalid",
            "/private/path",
            "Traceback",
        ] {
            assert!(!serialized.contains(secret));
        }
    }

    #[test]
    fn nonzero_exit_can_be_explained_without_a_structured_error_event() {
        let output = PipeOutput::parse(
            br#"@flacora {"event":"started"}
@flacora {"event":"log","message":"ConnectionRefusedError: private"}
"#,
        );
        assert_eq!(output.events.len(), 2);
        assert!(!output.summary.event_types.contains_key("error"));
        assert!(output.summary.diagnostic_hints.contains("network_failed"));
    }
}
