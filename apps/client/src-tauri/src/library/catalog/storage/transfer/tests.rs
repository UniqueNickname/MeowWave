use super::*;

#[test]
fn resume_requires_same_identity_and_exact_remaining_range() {
    let mut headers = header::HeaderMap::new();
    headers.insert(
        header::ETAG,
        header::HeaderValue::from_static("\"fixture\""),
    );
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("audio/wav"),
    );
    headers.insert(
        header::CONTENT_RANGE,
        header::HeaderValue::from_static("bytes 4-9/10"),
    );
    let check = |headers: &header::HeaderMap, length| {
        body_mode(
            StatusCode::PARTIAL_CONTENT,
            headers,
            length,
            "\"fixture\"",
            "audio/wav",
            4,
            10,
        )
    };
    assert_eq!(check(&headers, Some(6)), Some(BodyMode::Remainder));
    assert_eq!(check(&headers, Some(5)), None);
    headers.insert(
        header::CONTENT_RANGE,
        header::HeaderValue::from_static("bytes 3-9/10"),
    );
    assert_eq!(check(&headers, Some(6)), None);
    headers.insert(
        header::CONTENT_RANGE,
        header::HeaderValue::from_static("bytes 4-9/11"),
    );
    assert_eq!(check(&headers, Some(6)), None);
    headers.remove(header::CONTENT_RANGE);
    assert_eq!(
        body_mode(
            StatusCode::OK,
            &headers,
            Some(10),
            "\"fixture\"",
            "audio/wav",
            4,
            10
        ),
        Some(BodyMode::Full)
    );
    headers.insert(
        header::ETAG,
        header::HeaderValue::from_static("\"different\""),
    );
    assert_eq!(
        body_mode(
            StatusCode::OK,
            &headers,
            Some(10),
            "\"fixture\"",
            "audio/wav",
            4,
            10
        ),
        None
    );
}

#[tokio::test]
async fn interrupted_transfer_resumes_exact_bytes_using_range() {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };
    let bytes: Vec<u8> = (0..16384)
        .map(|i| ((i * 17 + i / 251) & 255) as u8)
        .collect(); // synthetic bytes
    let digest = hex_digest(&bytes);
    let expected = bytes.clone();
    let etag = format!("\"{digest}\"");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        for attempt in 0..2 {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(err)
                        if err.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(err) => panic!("loopback accept: {err}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut request = String::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                request.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let request = request.to_ascii_lowercase();
            if attempt == 0 {
                assert!(!request.contains("\r\nrange:"));
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nETag: {etag}\r\nConnection: close\r\n\r\n",bytes.len()).unwrap();
                socket.write_all(&bytes[..8192]).unwrap();
            } else {
                let offset: usize = request
                    .lines()
                    .find_map(|line| {
                        line.strip_prefix("range: bytes=")
                            .and_then(|value| value.strip_suffix('-'))
                    })
                    .expect("resume range")
                    .parse()
                    .unwrap();
                assert!((1..=8192).contains(&offset));
                assert!(request.contains(&format!("if-range: {etag}")), "{request}");
                write!(socket,"HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nContent-Range: bytes {offset}-16383/16384\r\nETag: {etag}\r\nConnection: close\r\n\r\n", bytes.len() - offset).unwrap();
                socket.write_all(&bytes[offset..]).unwrap();
            }
            socket.flush().unwrap();
        }
    });
    let grant = Grant {
        ticket: "fixture".into(),
        endpoint,
        object_key: digest,
        size_bytes: 16384,
        mime_type: "audio/wav".into(),
        duration_ms: None,
        origin: None,
        measured_audio: None,
        local_file: false,
        declared_import_origin: None,
        storage_class: Some("cache".into()),
    };
    let result = transfer(grant, 16384, &|_| true, None).await;
    server.join().unwrap();
    assert_eq!(std::fs::read(result.unwrap().path).unwrap(), expected);
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
