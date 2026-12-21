use super::*;
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
    thread,
    time::Instant,
};

use meowwave_native_music::lyrics::LyricsFormat;

fn fixture() -> (Uuid, LyricsQuery, Vec<u8>) {
    let recording = Uuid::new_v4();
    let query = LyricsQuery {
        title: "Synthetic".into(),
        artist: "Fixture".into(),
        album: None,
        duration_ms: Some(10_000),
        external_id: None,
        version_kind: None,
    };
    // Old manifests had neither candidate enrichment nor private edits.
    let manifest = serde_json::json!({
        "recording_id": recording.to_string(),
        "asset_id": Uuid::new_v4().to_string(),
        "provider": "lrclib",
        "query": query,
        "format": "lrc",
        "original": serde_json::json!({
            "id": 1, "trackName": "Synthetic", "artistName": "Fixture",
            "duration": 10.0, "instrumental": false, "plainLyrics": "A fixture",
            "syncedLyrics": "[offset:+200]\n[00:01.00]A fixture"
        }).to_string(),
        "checked_at": 0
    });
    (recording, query, serde_json::to_vec(&manifest).unwrap())
}

fn sha(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut result = String::new();
    for byte in Sha256::digest(bytes) {
        write!(&mut result, "{byte:02x}").unwrap();
    }
    result
}

fn endpoint(responses: Vec<Vec<u8>>) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let mut requests = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(4);
        for response in responses {
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "Storage request did not arrive");
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("Storage listener: {error}"),
                }
            };
            // Windows can inherit the listener's nonblocking mode on accept.
            // Keep accept bounded by the fixture deadline, but wait for HTTP bytes.
            socket.set_nonblocking(false).unwrap();
            let io_timeout = Some(Duration::from_secs(2));
            socket.set_read_timeout(io_timeout).unwrap();
            socket.set_write_timeout(io_timeout).unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                assert!(request.len() < 8192);
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            requests.push(String::from_utf8(request).unwrap());
            socket.write_all(&response).unwrap();
        }
        requests
    });
    (url, worker)
}

fn grant(ticket: &str, endpoint: &str, body: &[u8]) -> Grant {
    Grant {
        ticket: ticket.into(),
        endpoint: endpoint.into(),
        object_key: sha(body),
        size_bytes: body.len() as u64,
        mime_type: "application/json".into(),
    }
}

fn ok(body: &[u8], advertised_digest: &str) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: application/json\r\nETag: \"{advertised_digest}\"\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(body);
    response
}

#[test]
fn legacy_sidecar_keeps_authored_offset_and_is_scoped_to_version() {
    let (recording, mut query, bytes) = fixture();
    let legacy = serde_json::from_slice::<StoredLyrics>(&bytes).unwrap();
    assert!(legacy.metadata.is_none());
    let stored = original(legacy.clone(), recording, &query).unwrap();
    assert_eq!(stored.text.format, LyricsFormat::Lrc);
    assert_eq!(stored.text.offset_ms, 200);
    query.version_kind = Some("live".into());
    assert!(original(legacy.clone(), recording, &query).is_none());
    query.version_kind = None;
    assert!(original(legacy.clone(), Uuid::new_v4(), &query).is_none());
    let mut red = legacy;
    red.provider = "lrc_red".into();
    assert!(original(red, recording, &query).is_none());
}

#[tokio::test]
async fn reconnect_uses_a_new_signed_grant_and_new_digest_once() {
    let (recording, query, bytes) = fixture();
    let stale = serde_json::to_vec(&serde_json::json!({"outdated": true})).unwrap();
    let (url, worker) = endpoint(vec![
        b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".to_vec(),
        ok(&bytes, &sha(&bytes)),
    ]);
    let grants = Arc::new(Mutex::new(VecDeque::from([
        grant("stale-ticket", &url, &stale),
        grant("fresh-ticket", &url, &bytes),
    ])));
    let stored = fetch_with(|| std::future::ready(grants.lock().unwrap().pop_front()))
        .await
        .unwrap();
    assert!(original(stored, recording, &query).is_some());
    let requests = worker.join().unwrap();
    assert!(requests[0].starts_with(&format!("GET /v1/objects/lyrics/{}", sha(&stale))));
    assert!(requests[1].starts_with(&format!("GET /v1/objects/lyrics/{}", sha(&bytes))));
    assert!(requests[0]
        .to_ascii_lowercase()
        .contains("authorization: bearer stale-ticket"));
    assert!(requests[1]
        .to_ascii_lowercase()
        .contains("authorization: bearer fresh-ticket"));
}

#[tokio::test]
async fn interrupted_body_retries_from_a_new_ticket_without_retaining_partial_bytes() {
    let (recording, query, bytes) = fixture();
    let mut truncated = ok(&bytes, &sha(&bytes));
    truncated.truncate(truncated.len() - 1);
    let (url, worker) = endpoint(vec![truncated, ok(&bytes, &sha(&bytes))]);
    let mut requested = 0;
    let stored = fetch_with(|| {
        requested += 1;
        std::future::ready(Some(grant(&format!("attempt-{requested}"), &url, &bytes)))
    })
    .await
    .unwrap();
    assert!(original(stored, recording, &query).is_some());
    assert_eq!(requested, 2);
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 2);
    for (index, request) in requests.iter().enumerate() {
        let ticket = format!("authorization: bearer attempt-{}", index + 1);
        assert!(request.to_ascii_lowercase().contains(&ticket));
    }
}

#[tokio::test]
async fn corrupt_bytes_and_access_denial_do_not_consume_another_ticket() {
    let (_, _, bytes) = fixture();
    let mut corrupted = bytes.clone();
    corrupted[0] = b'[';
    for response in [
        ok(&corrupted, &sha(&bytes)),
        b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".to_vec(),
    ] {
        let (url, worker) = endpoint(vec![response]);
        let mut requested = 0;
        assert!(fetch_with(|| {
            requested += 1;
            std::future::ready(Some(grant("ticket", &url, &bytes)))
        })
        .await
        .is_none());
        assert_eq!(requested, 1);
        assert_eq!(worker.join().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn offline_or_disabled_grant_never_opens_storage() {
    let mut queried = 0;
    assert!(fetch_with(|| {
        queried += 1;
        std::future::ready(None)
    })
    .await
    .is_none());
    assert_eq!(queried, 1);
}

#[tokio::test]
async fn retries_at_most_once_when_storage_stays_unavailable() {
    let (_, _, bytes) = fixture();
    let busy =
        b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
            .to_vec();
    let (url, worker) = endpoint(vec![busy.clone(), busy]);
    let mut requested = 0;
    assert!(fetch_with(|| {
        requested += 1;
        std::future::ready(Some(grant("ticket", &url, &bytes)))
    })
    .await
    .is_none());
    assert_eq!(requested, 2);
    assert_eq!(worker.join().unwrap().len(), 2);
}
