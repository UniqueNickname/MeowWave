use super::*;

#[test]
fn fallback_slots_are_bounded_by_configured_budget() {
    let mut query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: Some("Album".into()),
        duration_ms: Some(180_000),
        external_id: None,
        version_kind: None,
    };
    assert_eq!(lookup_slots(&query, 30, true), 4);
    assert_eq!(lookup_slots(&query, 30, false), 3);
    assert_eq!(lookup_slots(&query, 2, false), 2);
    assert_eq!(lookup_slots(&query, 1, false), 1);
    query.album = None;
    assert_eq!(lookup_slots(&query, 30, true), 3);
    query.external_id = Some("1".into());
    assert_eq!(lookup_slots(&query, 30, false), 1);
}

#[test]
fn background_delay_tracks_window_and_retry_after() {
    let start = Instant::now();
    let mut budget = Budget {
        requests: VecDeque::new(),
        retry_until: None,
        summary_disabled_until: None,
        limit: 2,
    };
    assert_eq!(budget.delay(start, 1), Duration::ZERO);
    assert!(budget.reserve(start));
    assert_eq!(budget.delay(start, 1), INTERVAL);
    // A two-request search must not start with only one slot left.
    assert_eq!(budget.delay(start + INTERVAL, 2), WINDOW - INTERVAL);
    assert!(budget.reserve(start + INTERVAL));
    assert_eq!(budget.delay(start + INTERVAL, 1), WINDOW - INTERVAL);
    assert_eq!(budget.delay(start + WINDOW, 1), Duration::ZERO);
    budget.retry_until = Some(start + Duration::from_secs(120));
    assert_eq!(budget.delay(start + WINDOW, 1), WINDOW);
}

#[test]
fn interval_window_and_retry_after_are_enforced() {
    let start = Instant::now();
    let mut budget = Budget {
        requests: VecDeque::new(),
        retry_until: None,
        summary_disabled_until: None,
        limit: 2,
    };
    assert!(budget.reserve(start));
    assert!(!budget.reserve(start + Duration::from_millis(499)));
    assert!(budget.reserve(start + INTERVAL));
    assert!(!budget.reserve(start + Duration::from_secs(1)));
    assert!(budget.reserve(start + WINDOW));
    budget.retry_until = Some(start + Duration::from_secs(120));
    assert!(!budget.reserve(start + Duration::from_secs(90)));
    assert!(budget.reserve(start + Duration::from_secs(120)));
}

use serde_json::json;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

fn song_query() -> LyricsQuery {
    LyricsQuery {
        title: "Synthetic Song".into(),
        artist: "Fixture Artist".into(),
        album: Some("Fixture Album".into()),
        duration_ms: Some(180_000),
        external_id: None,
        version_kind: None,
    }
}

fn record(id: u64) -> serde_json::Value {
    json!({"id": id, "trackName": "Synthetic Song", "artistName": "Fixture Artist", "albumName": "Fixture Album", "duration": 180, "instrumental": false, "plainLyrics": "Synthetic line", "syncedLyrics": "[00:01.00]Synthetic line"})
}

fn summary(id: u64) -> serde_json::Value {
    let mut row = record(id);
    let object = row.as_object_mut().unwrap();
    object.remove("plainLyrics");
    object.remove("syncedLyrics");
    object.insert("hasPlainLyrics".into(), json!(true));
    object.insert("hasSyncedLyrics".into(), json!(true));
    row
}

struct Reply {
    path: &'static str,
    status: &'static str,
    mime: &'static str,
    body: String,
    chunked: bool,
    has_album: Option<bool>,
}
fn reply(path: &'static str, body: String) -> Reply {
    Reply {
        path,
        status: "200 OK",
        mime: "application/json",
        body,
        chunked: false,
        has_album: None,
    }
}

fn fixture_service(replies: Vec<Reply>) -> (LyricsService, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = thread::spawn(move || {
        for reply in replies {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("fixture request missing: {error}"),
                }
            };
            // Windows accepted sockets inherit the listener's nonblocking mode.
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let size = socket.read(&mut buf).unwrap();
                assert!(size > 0);
                request.extend_from_slice(&buf[..size]);
            }
            let request = String::from_utf8(request).unwrap();
            let target = request
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap();
            assert_eq!(target.split('?').next().unwrap(), reply.path);
            if let Some(expected) = reply.has_album {
                assert_eq!(target.contains("album_name="), expected);
            }
            assert!(request
                .to_ascii_lowercase()
                .contains("accept-encoding: identity"));
            let header = if reply.chunked {
                "Transfer-Encoding: chunked".into()
            } else {
                format!("Content-Length: {}", reply.body.len())
            };
            write!(
                socket,
                "HTTP/1.1 {}\r\nContent-Type: {}\r\n{}\r\nConnection: close\r\n\r\n",
                reply.status, reply.mime, header
            )
            .unwrap();
            // Oversized bodies can legitimately be rejected mid-stream.
            if reply.chunked {
                let _ = write!(
                    socket,
                    "{:x}\r\n{}\r\n0\r\n\r\n",
                    reply.body.len(),
                    reply.body
                );
            } else {
                let _ = socket.write_all(reply.body.as_bytes());
            }
        }
    });
    let mut service = LyricsService::new().unwrap();
    service.adapter = LrclibAdapter::new(true);
    service.http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    service.test_origin = Some(Url::parse(&format!("http://{address}")).unwrap());
    (service, server)
}

#[tokio::test]
async fn summary_fetches_only_selected_record_with_large_lyricsfile() {
    let mut row = record(3);
    row["lyricsfile"] = json!("synthetic metadata\n".repeat(65_536));
    let (service, fixture) = fixture_service(vec![
        reply("/api/v2/search", json!([summary(3)]).to_string()),
        reply("/api/get/3", row.to_string()),
    ]);
    let resolved = service.resolve_detailed(&song_query()).await.unwrap();
    assert_eq!(resolved.text.lines[0].text, "Synthetic line");
    assert!(!resolved.original.contains("lyricsfile"));
    fixture.join().unwrap();
    assert_eq!(service.budget.lock().await.requests.len(), 2);
}

#[tokio::test]
async fn malformed_summary_falls_back_to_large_legacy_array() {
    let mut row = record(3);
    row["lyricsfile"] = json!("synthetic metadata\n".repeat(65_536));
    let (service, fixture) = fixture_service(vec![
        reply("/api/v2/search", "invalid json".into()),
        reply("/api/search", json!([row]).to_string()),
    ]);
    assert!(service.resolve_detailed(&song_query()).await.is_ok());
    fixture.join().unwrap();
}

#[tokio::test]
async fn selected_id_must_match_and_recover_with_legacy_search() {
    let (service, fixture) = fixture_service(vec![
        reply("/api/v2/search", json!([summary(3)]).to_string()),
        reply("/api/get/3", record(4).to_string()),
        reply("/api/search", json!([record(5)]).to_string()),
    ]);
    let resolved = service.resolve_detailed(&song_query()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&resolved.original).unwrap()["id"],
        5
    );
    fixture.join().unwrap();
    assert_eq!(service.budget.lock().await.requests.len(), 3);
}

#[tokio::test]
async fn oversized_summary_and_malformed_legacy_use_exact_lookup() {
    let mut oversized = reply("/api/v2/search", "x".repeat(SUMMARY_LIMIT + 1));
    oversized.chunked = true;
    let (service, fixture) = fixture_service(vec![
        oversized,
        reply("/api/search", "invalid json".into()),
        reply("/api/get", record(7).to_string()),
    ]);
    assert!(service.resolve_detailed(&song_query()).await.is_ok());
    fixture.join().unwrap();
}

#[tokio::test]
async fn rate_limit_does_not_trigger_extra_requests() {
    let mut limited = reply("/api/v2/search", String::new());
    limited.status = "429 Too Many Requests";
    let (service, fixture) = fixture_service(vec![limited]);
    let failure = service.resolve_detailed(&song_query()).await.err().unwrap();
    assert_eq!(failure.reason, "http_429");
    fixture.join().unwrap();
    assert_eq!(service.budget.lock().await.requests.len(), 1);
}

#[tokio::test]
async fn tied_summary_uses_full_records_without_arbitrary_selection() {
    let mut second = record(4);
    second["syncedLyrics"] = json!("[00:01.00]Different synthetic line");
    let (service, fixture) = fixture_service(vec![
        reply(
            "/api/v2/search",
            json!([summary(3), summary(4)]).to_string(),
        ),
        reply("/api/search", json!([record(3), second]).to_string()),
        reply("/api/search", json!([record(3), record(4)]).to_string()),
    ]);
    // Legacy broad fallback can resolve a tie only if both texts agree.
    let resolved = service.resolve_detailed(&song_query()).await.unwrap();
    assert_eq!(resolved.text.lines[0].text, "Synthetic line");
    fixture.join().unwrap();
}

#[tokio::test]
async fn v2_unsupported_is_not_a_permanent_search_error() {
    let mut unsupported = reply("/api/v2/search", "not found".into());
    unsupported.status = "404 Not Found";
    let (service, fixture) = fixture_service(vec![
        unsupported,
        reply("/api/search", "[]".into()),
        reply("/api/search", "[]".into()),
    ]);
    let failure = service.resolve_detailed(&song_query()).await.err().unwrap();
    assert_eq!(failure.error, LyricsError::LyricsNotFound);
    fixture.join().unwrap();
}

#[tokio::test]
async fn repeatedly_oversized_record_remains_retryable() {
    let mut oversized = reply("/api/get/3", "x".repeat(RECORD_LIMIT + 1));
    oversized.chunked = true;
    let (service, fixture) = fixture_service(vec![
        reply("/api/v2/search", json!([summary(3)]).to_string()),
        oversized,
        reply("/api/search", "[]".into()),
        reply("/api/search", "[]".into()),
    ]);
    let failure = service.resolve_detailed(&song_query()).await.err().unwrap();
    assert_eq!(failure.reason, "response_size");
    assert_eq!(failure.error, LyricsError::LyricsUnavailable);
    fixture.join().unwrap();
}

#[tokio::test]
async fn unsupported_summary_keeps_broad_fallback_after_exact_miss() {
    let mut unsupported = reply("/api/v2/search", "not found".into());
    unsupported.status = "404 Not Found";
    let mut exact_miss = reply("/api/get", "not found".into());
    exact_miss.status = "404 Not Found";
    let mut other_edition = record(7);
    other_edition["albumName"] = json!("Alternate edition");
    let mut scoped = reply("/api/search", "invalid json".into());
    scoped.has_album = Some(true);
    let mut broad = reply("/api/search", json!([other_edition]).to_string());
    broad.has_album = Some(false);
    let (service, fixture) = fixture_service(vec![
        unsupported,
        scoped,
        exact_miss,
        broad,
        reply("/api/search", json!([record(8)]).to_string()),
    ]);
    let first = service.resolve_detailed(&song_query()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&first.original).unwrap()["id"],
        7
    );
    // An explicitly absent beta endpoint is not tried again for each track.
    let second = service.resolve_detailed(&song_query()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&second.original).unwrap()["id"],
        8
    );
    fixture.join().unwrap();
    assert_eq!(service.budget.lock().await.requests.len(), 5);
}

#[test]
fn beta_probe_is_reenabled_after_cooldown_without_exceeding_budget() {
    let start = Instant::now();
    let mut budget = Budget {
        requests: VecDeque::new(),
        retry_until: None,
        summary_disabled_until: Some(start + SUMMARY_RECHECK),
        limit: 30,
    };
    let query = song_query();
    assert!(!budget.can_probe_summary(&query, start));
    assert_eq!(budget.lookup_slots(&query, start), 3);
    assert!(budget.can_probe_summary(&query, start + SUMMARY_RECHECK));
    assert_eq!(budget.lookup_slots(&query, start + SUMMARY_RECHECK), 4);
    budget.limit = 3;
    assert!(!budget.can_probe_summary(&query, start + SUMMARY_RECHECK));
    assert_eq!(budget.lookup_slots(&query, start + SUMMARY_RECHECK), 3);
}
