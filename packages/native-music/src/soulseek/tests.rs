use super::*;
use crate::{matching, transport::fixture, MusicProvider};
use serde_json::json;

fn step(method: &'static str, path: &'static str, value: serde_json::Value) -> fixture::Step {
    fixture::Step {
        method,
        host: "127.0.0.1",
        path,
        content_type: "application/json",
        body: serde_json::to_vec(&value).unwrap(),
    }
}
#[test]
fn local_config_enforces_loopback_and_credentials() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Config::new(
        "http://127.0.0.1:5030",
        "0123456789abcdef",
        dir.path().to_path_buf()
    )
    .is_ok());
    for bad in [
        "https://example.org:5030",
        "http://localhost:5030",
        "http://127.0.0.1:5030/api",
        "http://user@127.0.0.1:5030",
    ] {
        assert!(Config::new(bad, "0123456789abcdef", dir.path().to_path_buf()).is_err());
    }
    assert!(Config::new("http://127.0.0.1:5030", "short", dir.path().to_path_buf()).is_err());
}
#[test]
fn search_uses_slskd_contract_strict_credits_and_lossless_quality() {
    let dir = tempfile::tempdir().unwrap();
    let config = Config::new(
        "http://127.0.0.1:5030",
        "0123456789abcdef",
        dir.path().to_path_buf(),
    )
    .unwrap();
    let id = "00000000-0000-4000-8000-000000000001";
    let files = json!([
        {"filename":"shared\\Artist\\Album\\01 - Song.mp3","size":9000000,"length":180,"bitRate":320},
        {"filename":"shared\\Artist\\Album\\01 - Song.flac","size":30000000,"length":180,"bitDepth":16,"sampleRate":44100},
        {"filename":"shared\\Artist\\Album\\01 - Song.flac","size":40000000,"length":180,"bitDepth":24,"sampleRate":96000},
        {"filename":"shared\\Other\\Album\\Song.flac","size":30000000,"length":180},
        {"filename":"shared\\Artist\\Album\\Song (Live).flac","size":30000000,"length":180},
        {"filename":"shared\\Artist\\Album\\Song.flac","size":30000000},
        {"filename":"shared\\Artist\\Album\\..\\Song.flac","size":30000000,"length":180}
    ]);
    let result = fixture::run(
        vec![
            step(
                "POST",
                "/api/v0/searches",
                json!({"id":id,"isComplete":false}),
            ),
            step(
                "GET",
                "/api/v0/searches/00000000-0000-4000-8000-000000000001",
                json!({"id":id,"isComplete":true}),
            ),
            step(
                "GET",
                "/api/v0/searches/00000000-0000-4000-8000-000000000001/responses",
                json!([{"username":"private-peer","hasFreeUploadSlot":true,"queueLength":0,"uploadSpeed":123456,"files":files}]),
            ),
            step(
                "DELETE",
                "/api/v0/searches/00000000-0000-4000-8000-000000000001",
                json!({}),
            ),
        ],
        vec![],
        || {
            run(search_inner(
                &config,
                &client().unwrap(),
                "Artist Song",
                &|| true,
            ))
            .unwrap()
        },
    );
    assert_eq!(result.len(), 5);
    assert!(result
        .iter()
        .all(|t| t.provider == MusicProvider::Soulseek && valid_id(&t.external_id)));
    let matched: Vec<_> = result
        .iter()
        .filter(|t| matching::matches_track("Artist", "Song", 180_000, t))
        .collect();
    assert_eq!(matched.len(), 3);
    assert!(quality(&matched[0].external_id) > quality(&matched[1].external_id));
    assert!(quality(&matched[1].external_id) > quality(&matched[2].external_id));
    let public = serde_json::to_string(&result).unwrap();
    assert!(!public.contains("private-peer") && !public.contains("shared"));
}

#[test]
fn batch_transfer_copies_only_the_new_verified_file_and_cleans_staging() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    let downloads = tempfile::tempdir().unwrap();
    let managed = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let root = downloads.path().to_path_buf();
    let worker = std::thread::spawn(move || {
        let transfer_id = "00000000-0000-4000-8000-000000000011";
        let filename = "share\\Artist\\Album\\Song.flac";
        let (mut connection, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&mut connection);
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        assert!(request.starts_with("POST /api/v0/transfers/downloads/batches "));
        let mut length = 0;
        let mut authenticated = false;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            if header == "\r\n" {
                break;
            }
            if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if header.to_ascii_lowercase().starts_with("x-api-key:") {
                authenticated = header.trim_end().ends_with("0123456789abcdef");
            }
        }
        assert!(authenticated);
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["username"], "peer");
        assert_eq!(body["files"][0]["filename"], filename);
        let folder = body["options"]["destination"].as_str().unwrap();
        assert!(folder.starts_with("meowwave-") && !folder.contains(['/', '\\']));
        let batch = body["id"].as_str().unwrap();
        let state = json!({"id":transfer_id,"username":"peer","filename":filename,"size":8,"bytesTransferred":8,"state":"Completed, Succeeded"});
        let reply =
            json!({"batch":{"id":batch,"transfers":[state.clone()]},"failures":[]}).to_string();
        write!(connection,"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",reply.len(),reply).unwrap();
        drop(connection);
        std::fs::write(root.join(folder).join("Song.flac"), b"fLaCtest").unwrap();
        let (mut connection, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&mut connection);
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        assert!(request.starts_with(&format!(
            "GET /api/v0/transfers/downloads/peer/{transfer_id} "
        )));
        let reply = state.to_string();
        write!(connection,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",reply.len(),reply).unwrap();
    });
    let config = Config::new(
        &format!("http://{address}"),
        "0123456789abcdef",
        downloads.path().to_path_buf(),
    )
    .unwrap();
    let candidate = candidates::Candidate {
        username: "peer".into(),
        filename: "share\\Artist\\Album\\Song.flac".into(),
        size: 8,
        duration_ms: 180_000,
        extension: "flac".into(),
        quality: 1,
    };
    let prepared = run(transfer::download(
        &config,
        &client().unwrap(),
        &candidate,
        managed.path(),
        &|_| true,
    ))
    .unwrap();
    assert_eq!(std::fs::read(&prepared.path).unwrap(), b"fLaCtest");
    assert_eq!(prepared.expected_duration_ms, Some(180_000));
    assert!(std::fs::read_dir(downloads.path())
        .unwrap()
        .next()
        .is_none());
    worker.join().unwrap();
}
