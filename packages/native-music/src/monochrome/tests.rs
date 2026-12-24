use super::*;
use crate::transport::fixture::Step;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;

fn search_fixture() -> Step {
    Step {
        method: "GET",
        host: HOST,
        path: "/catalog/search/tracks",
        content_type: "application/json",
        body: serde_json::to_vec(&json!({
            "tracks": [{
                "trackId": id(),
                "title": "Song",
                "artistNames": ["Artist"],
                "albumTitle": "Album",
                "duration": 2000,
                "playable": true
            }]
        }))
        .unwrap(),
    }
}

fn session_fixture() -> Step {
    Step {
        method: "POST",
        host: "apiv2.monochrome.st",
        path: "/session",
        content_type: "application/json",
        body: serde_json::to_vec(&json!({"session": "s", "expires": 999_999_999u64})).unwrap(),
    }
}

fn id() -> String {
    "x:Q9z1yW2eR3t4Y5u6I7o8pA9sD0fG1hJ2kL3zX8cV012".to_owned()
}

fn play_fixture() -> Step {
    let path: String = format!("/v2/play/{}", id());
    Step {
        method: "GET",
        host: HOST,
        path: Box::leak(path.into_boxed_str()),
        content_type: "application/json",
        body: serde_json::to_vec(&json!({
            "url": "https://cdn.monochrome.st/a.flac",
            "rid": "r"
        }))
        .unwrap(),
    }
}

fn report_fixture() -> Step {
    Step {
        method: "POST",
        host: HOST,
        path: "/v2/report/r",
        content_type: "application/json",
        body: Vec::new(),
    }
}

fn flac_fixture() -> Step {
    // Untagged stream, like the real Monochrome play response; `tag()` writes
    // the catalog metadata before `verify()` reads it back.
    let bytes = STANDARD
        .decode(
            include_str!("../../tests/fixtures/audio-quality/silence.flac.b64")
                .trim()
                .replace('\n', "")
                .as_str(),
        )
        .unwrap();
    Step {
        method: "GET",
        host: "cdn.monochrome.st",
        path: "/a.flac",
        content_type: "audio/flac",
        body: bytes,
    }
}

#[test]
fn search_requires_a_challenge_hook_and_download_saves_a_verified_flac() {
    assert!(valid_id(&id()));
    assert!(!valid_id("x:short"));
    set_challenge(|| Ok("cf-token".to_owned()));
    let dir = tempfile::tempdir().unwrap();
    crate::transport::fixture::run(
        vec![
            search_fixture(),
            session_fixture(),
            play_fixture(),
            report_fixture(),
            flac_fixture(),
        ],
        vec![],
        || {
            let titles = vec!["Song".to_owned()];
            let tracks = search("Artist Song", &titles, &|| true).unwrap();
            assert_eq!(tracks.len(), 1);
            assert_eq!(tracks[0].external_id, id());
            assert_eq!(tracks[0].duration_ms, Some(2000));
            let file = prepare(&id(), dir.path(), |_| true).unwrap();
            assert_eq!(file.expected_duration_ms, Some(2000));
            assert!(file.path.starts_with(dir.path()));
            drop(file);
        },
    );
    *SESSION.lock().unwrap() = None;
    *CHALLENGE.lock().unwrap() = None;
    assert_eq!(
        probe_download(&id()),
        Err(MusicError::ProviderAuthenticationRequired)
    );
}
