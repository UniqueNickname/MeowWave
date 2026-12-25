use super::*;

#[tokio::test]
async fn uploads_fixture_bytes_with_ticket_and_identity() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().route(
        "/v1/objects/audio/download",
        axum::routing::put(|headers: HeaderMap, body: axum::body::Bytes| async move {
            assert_eq!(headers[header::AUTHORIZATION], "Bearer fixture-ticket");
            assert_eq!(headers[header::CONTENT_LENGTH], "3");
            assert_eq!(headers["x-meowwave-source-id"], "fixture-source");
            assert_eq!(headers["x-meowwave-duration-ms"], "1000");
            assert_eq!(
                headers["x-meowwave-sha256"],
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            );
            assert_eq!(body.as_ref(), b"abc");
            StatusCode::NO_CONTENT
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("fixture");
    tokio::fs::write(&file, b"abc").await.unwrap();
    let destination = Destination {
        endpoint,
        ticket: "fixture-ticket".into(),
    };
    assert_eq!(
        upload_file(
            &destination,
            &file,
            3,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "fixture-source",
            1000,
        )
        .await,
        Ok(())
    );
    server.abort();
}

#[test]
fn upload_uses_only_the_configured_storage_origin() {
    for origin in ["https://storage.local", "http://127.0.0.1:8000"] {
        assert_eq!(
            destination_url(origin).unwrap().path(),
            "/v1/objects/audio/download"
        );
    }
    for origin in [
        "http://storage.local",
        "https://user:pass@storage.local",
        "https://storage.local/path",
        "https://storage.local/?ticket=secret",
    ] {
        assert!(destination_url(origin).is_err());
    }
}
