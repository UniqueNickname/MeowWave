//! Run a local, non-musical fake executable that fails without an error event.
use super::*;
use crate::search_trace::{scoped, SearchTrace};

#[test]
fn process_failure_without_protocol_error_has_safe_pipe_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    fake(dir.path(), "catalog", "metadata", true);
    fake(dir.path(), "downloader", "downloader", false);
    let config = Config::load(dir.path().into(), "catalog,downloader").unwrap();
    let extension = &config.downloaders[0];
    install_script(
        &extension.program,
        r#"#!/bin/sh
printf '%s
' '@flacora {"event":"started"}'
printf '%s
' '@flacora {"event":"progress","message":"private-token"}' >&2
printf '%s
' 'ModuleNotFoundError: private-token /private/path' >&2
exit 1
"#,
    );
    let trace = SearchTrace::for_test(dir.path());
    let result = scoped(Some(&trace), || {
        process::run(extension, &[], Duration::from_secs(5), || true)
    });
    assert!(matches!(result, Err(MusicError::ProviderFailed)));
    let log = std::fs::read_to_string(
        dir.path()
            .join("Synthetic Song — Synthetic Artist — 2000ms.log"),
    )
    .unwrap();
    let row: Value = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["stage"] == "flacora_extension_finished")
        .unwrap();
    let data = &row["details"];
    assert_eq!(data["exit_code"], 1);
    assert_eq!(data["failure_without_error_event"], true);
    assert_eq!(data["errors"], json!([]));
    assert_eq!(data["stdout"]["last_event_types"], json!(["started"]));
    assert_eq!(data["stderr"]["last_event_types"], json!(["progress"]));
    assert_eq!(
        data["stderr"]["diagnostic_hints"],
        json!(["missing_dependency"])
    );
    assert!(!log.contains("private-token"));
    assert!(!log.contains("/private/path"));
}

#[test]
fn unsupported_catalog_metadata_lookup_is_explained_without_a_request() {
    let dir = tempfile::tempdir().unwrap();
    let trace = SearchTrace::for_test(dir.path());
    let example = Url::parse("https://www.qobuz.com/track/123").unwrap();
    let result = scoped(Some(&trace), || {
        metadata::fetch(&example, Duration::from_secs(1))
    });
    assert!(result.is_none());
    let text = std::fs::read_to_string(
        dir.path()
            .join("Synthetic Song — Synthetic Artist — 2000ms.log"),
    )
    .unwrap();
    let row: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(row["stage"], "flacora_metadata_lookup");
    assert_eq!(row["details"]["result"], "direct_lookup_unsupported");
    assert_eq!(row["details"]["service"], "Qobuz");
    assert!(!text.contains("https://"));
}

#[test]
fn qobuz_catalog_fields_distinguish_missing_null_and_alternate_shapes() {
    let item = json!({
        "title":"Synthetic Song", "detail":"Synthetic Artist",
        "url":"https://qobuz.com/track/42?token=private-token",
        "duration_ms":null, "duration":"180", "durationMs":180000,
        "isrc": "invalid-private-id", "metadata":{"duration_seconds":180},
        "recording":{"ISRC":"ZZAAA2600001"}, "private-token":"private-value"
    });
    let fields = metadata::catalog_field_shapes(&item);
    assert_eq!(fields["identity"]["detail"], "string");
    assert_eq!(fields["identity"]["artist"], "missing");
    assert_eq!(fields["recording_fields"]["duration_ms"], "null");
    assert_eq!(fields["recording_fields"]["duration"], "string");
    assert_eq!(fields["recording_fields"]["durationMs"], "number");
    assert_eq!(fields["nested_metadata"]["duration_seconds"], "number");
    assert_eq!(fields["nested_recording"]["ISRC"], "string");
    assert_eq!(fields["duration_ms_valid"], false);
    assert_eq!(fields["isrc_valid"], false);
    let serialized = fields.to_string();
    assert!(!serialized.contains("private"));
    assert!(!serialized.contains("https://"));
    assert!(!serialized.contains("ZZAAA2600001"));
    let valid =
        metadata::catalog_field_shapes(&json!({"duration_ms":180000,"isrc":"ZZAAA2600001"}));
    assert_eq!(valid["duration_ms_valid"], true);
    assert_eq!(valid["isrc_valid"], true);
}
