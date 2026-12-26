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
