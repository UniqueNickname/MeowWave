//! Only synthetic transport fixtures; no real service or media access.
use super::*;
use crate::search_trace::{scoped, SearchTrace};

const SECRET: &str = "private-fixture-token";

fn with_trace(steps: Vec<Step>, action: impl FnOnce(&Path)) -> Vec<Value> {
    let _fixture = FixtureState::acquire();
    let dir = tempfile::tempdir().unwrap();
    let trace = SearchTrace::for_test(dir.path());
    scoped(Some(&trace), || {
        crate::transport::fixture::run(steps, vec![], || action(dir.path()));
    });
    let log = std::fs::read_to_string(
        dir.path()
            .join("Synthetic Song — Synthetic Artist — 2000ms.log"),
    )
    .unwrap();
    assert!(!log.contains(SECRET));
    assert!(!log.contains("https://"));
    assert!(!log.contains(dir.path().to_string_lossy().as_ref()));
    log.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn count(rows: &[Value], stage: &str, phase: &str, reason: &str) -> usize {
    rows.iter()
        .filter(|row| {
            row["stage"] == stage
                && row["details"]["phase"] == phase
                && row["details"]["reason"] == reason
        })
        .count()
}

fn shared_session() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    set_session(Some((SECRET.to_owned(), now + 60_000)));
}

#[test]
fn missing_media_location_is_distinct_from_download_failure() {
    let mut steps = vec![search_fixture()];
    for _ in 0..3 {
        let mut step = play_fixture();
        step.body = serde_json::to_vec(&json!({"rid":SECRET})).unwrap();
        steps.push(step);
    }
    let rows = with_trace(steps, |dir| {
        shared_session();
        search_with_retry("Artist Song", &["Song".into()]);
        assert!(matches!(
            prepare(&id(), dir, |_| true),
            Err(MusicError::ProviderFailed)
        ));
    });
    assert_eq!(
        count(
            &rows,
            "monochrome_failure",
            "play",
            "missing_media_location"
        ),
        3
    );
    assert_eq!(
        rows.iter()
            .filter(|row| row["stage"] == "monochrome_http_response"
                && row["details"]["phase"] == "play"
                && row["details"]["status"] == 200)
            .count(),
        3
    );
}

#[test]
fn non_audio_response_has_its_own_stream_diagnostic() {
    let mut steps = vec![search_fixture()];
    for _ in 0..3 {
        let mut bad = flac_fixture();
        bad.body = SECRET.as_bytes().to_vec();
        bad.content_type = "text/plain";
        steps.extend([play_fixture(), report_fixture(), bad]);
    }
    let rows = with_trace(steps, |dir| {
        shared_session();
        search_with_retry("Artist Song", &["Song".into()]);
        assert!(matches!(
            prepare(&id(), dir, |_| true),
            Err(MusicError::ProviderFailed)
        ));
    });
    assert_eq!(
        count(
            &rows,
            "monochrome_failure",
            "stream",
            "invalid_audio_signature"
        ),
        3
    );
    assert!(rows
        .iter()
        .any(|row| row["stage"] == "monochrome_stream_received"
            && row["details"]["flac_signature"] == false
            && row["details"]["received_bytes"] == SECRET.len()));
}

#[test]
fn missing_authentication_is_identified_without_credentials() {
    let rows = with_trace(vec![search_fixture()], |dir| {
        search_with_retry("Artist Song", &["Song".into()]);
        assert!(matches!(
            prepare(&id(), dir, |_| true),
            Err(MusicError::ProviderAuthenticationRequired)
        ));
    });
    assert_eq!(
        count(
            &rows,
            "monochrome_failure",
            "session",
            "authentication_required"
        ),
        3
    );
}

#[test]
fn synthetic_success_records_validation_and_attempt_result() {
    let rows = with_trace(
        vec![
            search_fixture(),
            play_fixture(),
            report_fixture(),
            flac_fixture(),
        ],
        |dir| {
            shared_session();
            search_with_retry("Artist Song", &["Song".into()]);
            let file = prepare(&id(), dir, |_| true).unwrap();
            assert!(file.path.is_file());
        },
    );
    assert!(rows
        .iter()
        .any(|row| row["stage"] == "monochrome_verification"
            && row["details"]["matched"] == true
            && row["details"]["duration_matches"] == true));
    assert!(rows
        .iter()
        .any(|row| row["stage"] == "monochrome_attempt_finished"
            && row["details"]["phase"] == "verified"
            && row["details"]["error"].is_null()));
}

#[test]
fn actual_http_failure_status_is_logged_without_response_body() {
    let _fixture = FixtureState::acquire();
    let dir = tempfile::tempdir().unwrap();
    let trace = SearchTrace::for_test(dir.path());
    let mut steps = vec![search_fixture()];
    for _ in 0..3 {
        let mut step = play_fixture();
        step.body = SECRET.as_bytes().to_vec();
        steps.push(step);
    }
    scoped(Some(&trace), || {
        crate::transport::fixture::run_with_statuses(
            steps,
            vec![],
            vec![200, 503, 503, 503],
            || {
                shared_session();
                search_with_retry("Artist Song", &["Song".into()]);
                assert!(matches!(
                    prepare(&id(), dir.path(), |_| true),
                    Err(MusicError::ProviderFailed)
                ));
            },
        );
    });
    let text = std::fs::read_to_string(
        dir.path()
            .join("Synthetic Song — Synthetic Artist — 2000ms.log"),
    )
    .unwrap();
    assert!(!text.contains(SECRET));
    let rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        rows.iter()
            .filter(|row| row["stage"] == "monochrome_http_response"
                && row["details"]["phase"] == "play"
                && row["details"]["status"] == 503)
            .count(),
        3
    );
}

#[test]
fn rejected_media_address_is_classified_without_disclosing_signed_url() {
    let mut steps = vec![search_fixture()];
    for _ in 0..3 {
        let mut step = play_fixture();
        step.body = serde_json::to_vec(&json!({
            "rid": SECRET,
            "url": format!("https://{SECRET}.cdn.example.com/{SECRET}?token={SECRET}"),
        }))
        .unwrap();
        steps.push(step);
    }
    let rows = with_trace(steps, |dir| {
        shared_session();
        search_with_retry("Artist Song", &["Song".into()]);
        assert!(matches!(
            prepare(&id(), dir, |_| true),
            Err(MusicError::ProviderFailed)
        ));
    });
    let rejected: Vec<_> = rows
        .iter()
        .filter(|row| row["stage"] == "monochrome_media_location_rejected")
        .collect();
    assert_eq!(rejected.len(), 3);
    for row in rejected {
        assert_eq!(row["details"]["phase"], "play_response");
        assert_eq!(row["details"]["reason"], "host_not_allowlisted");
        assert_eq!(row["details"]["scheme"], "https");
        assert_eq!(row["details"]["domain_suffix"], "example.com");
        assert_eq!(row["details"]["query_present"], true);
    }
}

#[test]
fn media_address_validation_keeps_the_existing_admission_rules() {
    for (url, reason) in [
        ("http://conductor.monochrome.st/", "non_https_scheme"),
        ("https://user@conductor.monochrome.st/", "username_present"),
        (
            "https://:password@conductor.monochrome.st/",
            "password_present",
        ),
        ("https://conductor.monochrome.st:444/", "non_default_port"),
        ("https://conductor.monochrome.st/#x", "fragment_present"),
        ("https://example.com/", "host_not_allowlisted"),
        ("https://127.0.0.1/", "host_not_allowlisted"),
    ] {
        let parsed = Url::parse(url).unwrap();
        assert_eq!(media_location_rejection(&parsed), Some(reason));
        assert!(!media_host(&parsed, "test"));
    }
    for url in [
        "https://conductor.monochrome.st/",
        "https://cdn.monochrome.st/fixture?opaque=1",
        "https://cdn.monochrome.st:443/fixture",
    ] {
        let parsed = Url::parse(url).unwrap();
        assert_eq!(media_location_rejection(&parsed), None);
        assert!(media_host(&parsed, "test"));
    }
}
