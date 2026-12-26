use super::*;
use crate::transport::fixture::Step;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;

// HTTP fixtures are thread-local, but Monochrome's session, challenge and
// candidate caches are global. Hold this guard across the entire scenario,
// including setup and assertions outside the HTTP fixture.
static FIXTURE_LOCK: Mutex<()> = Mutex::new(());

struct FixtureState {
    _guard: std::sync::MutexGuard<'static, ()>,
}

fn reset_fixture_state() {
    *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *EXTERNAL.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *CHALLENGE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

impl FixtureState {
    fn acquire() -> Self {
        let guard = FIXTURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_fixture_state();
        Self { _guard: guard }
    }
}

impl Drop for FixtureState {
    fn drop(&mut self) {
        reset_fixture_state();
    }
}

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

/// Real-HTTP tests share the single WORK lock; retry while a sibling test holds it.
fn search_with_retry(query: &str, titles: &[String]) -> Vec<ExternalTrack> {
    for attempt in 0..300 {
        match search(query, titles, &|| true) {
            Ok(tracks) => return tracks,
            Err(MusicError::DiscoveryBusy) => {
                if attempt == 299 {
                    panic!("search stayed busy");
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => panic!("search: {e:?}"),
        }
    }
    unreachable!()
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
fn real_stream_file_tags_and_verifies() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("greschnaya.flac");
    if !path.exists() {
        return;
    }
    let c = Candidate {
        track: ExternalTrack {
            provider: MusicProvider::Monochrome,
            external_id: "x:8I-7-UvkzOFXmVNUFhhJz9V484tFlRAX7L1DdAoowp0".to_owned(),
            title: "ГРЕШНАЯ КРОВЬ".to_owned(),
            channel: None,
            artists: vec!["ТЕППО".to_owned()],
            duration_ms: Some(213429),
        },
        isrc: Some("RUAH62503846".to_owned()),
    };
    tag(&path, &c).unwrap();
    verify(&path, &c).unwrap();
}

#[test]
fn real_api_full_download_cycle() {
    let token = std::fs::read_to_string("C:/Users/Ivan/AppData/Local/Temp/opencode/mono-token.txt")
        .unwrap_or_default();
    let token = token.trim().to_owned();
    if token.is_empty() {
        return;
    }
    let _fixture = FixtureState::acquire();
    let challenge_token = token.clone();
    set_challenge(move || Ok(challenge_token.clone()));
    let dir = tempfile::tempdir().unwrap();
    let titles = vec!["ГРЕШНАЯ КРОВЬ".to_owned()];
    let tracks = search_with_retry("ТЕППО ГРЕШНАЯ КРОВЬ", &titles);
    assert_eq!(
        tracks.len(),
        1,
        "search found {}",
        tracks
            .iter()
            .map(|t| t.external_id.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    let id = tracks[0].external_id.clone();
    let session = match block_on(session()) {
        Ok(session) => session,
        // Stale one-time token in the file; skip instead of failing the suite.
        Err(MusicError::ProviderAuthenticationRequired) => {
            eprintln!("monochrome token stale, skipping full cycle");
            return;
        }
        Err(e) => panic!("session: {e:?}"),
    };
    eprintln!("session ok: {}", &session[..20.min(session.len())]);
    let (url, rid) = match block_on(play(&id, None)) {
        Ok(result) => result,
        // The one-time token also expires between issue and play; skip.
        Err(MusicError::ProviderAuthenticationRequired) => {
            eprintln!("monochrome session rejected at play, skipping full cycle");
            return;
        }
        Err(e) => panic!("play: {e:?}"),
    };
    eprintln!(
        "play ok: rid={rid} url_host={}",
        url.host_str().unwrap_or("?")
    );
    let path = dir.path().join("audio.flac");
    block_on(stream(url, &path, |_| true))
        .map_err(|e| eprintln!("stream: {e:?}"))
        .unwrap();
    eprintln!(
        "stream ok: {} bytes",
        std::fs::metadata(&path).unwrap().len()
    );
    let c = candidate(&id).unwrap();
    tag(&path, &c).map_err(|e| eprintln!("tag: {e:?}")).unwrap();
    eprintln!("tag ok");
    verify(&path, &c)
        .map_err(|e| eprintln!("verify: {e:?}"))
        .unwrap();
    eprintln!("verify ok");
}

#[test]
fn search_requires_a_challenge_hook_and_download_saves_a_verified_flac() {
    let _fixture = FixtureState::acquire();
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
            let tracks = search_with_retry("Artist Song", &titles);
            assert_eq!(tracks.len(), 1);
            assert_eq!(tracks[0].external_id, id());
            assert_eq!(tracks[0].duration_ms, Some(2000));
            let file = loop {
                match prepare(&id(), dir.path(), |_| true) {
                    Ok(file) => break file,
                    Err(MusicError::DiscoveryBusy) => {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    Err(e) => panic!("prepare: {e:?}"),
                }
            };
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

#[test]
fn a_shared_session_replaces_the_challenge_hook() {
    let _fixture = FixtureState::acquire();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let expires_at = now + 3_600_000;
    set_session(Some(("shared".to_owned(), expires_at)));
    assert!(cached_session(&EXTERNAL).is_some());
    // An expired pair clears the shared session instead of failing later.
    set_session(Some((
        "stale".to_owned(),
        expires_at.saturating_sub(7_200_000),
    )));
    assert!(cached_session(&EXTERNAL).is_none());
    set_session(Some(("shared".to_owned(), expires_at)));
    let dir = tempfile::tempdir().unwrap();
    crate::transport::fixture::run(
        vec![
            search_fixture(),
            play_fixture(),
            report_fixture(),
            flac_fixture(),
        ],
        vec![],
        || {
            let titles = vec!["Song".to_owned()];
            search_with_retry("Artist Song", &titles);
            let file = loop {
                match prepare(&id(), dir.path(), |_| true) {
                    Ok(file) => break file,
                    Err(MusicError::DiscoveryBusy) => {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    Err(e) => panic!("prepare: {e:?}"),
                }
            };
            drop(file);
        },
    );
    assert!(probe_download(&id()).is_ok());
    *EXTERNAL.lock().unwrap() = None;
}

mod diagnostics;
