use super::*;

#[tokio::test]
async fn uploads_fixture_bytes_with_ticket_and_identity() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().route(
        "/v1/objects/audio/download",
        axum::routing::put(|headers: HeaderMap, body: axum::body::Bytes| async move {
            let ticket = &headers[header::AUTHORIZATION];
            assert!(ticket == "Bearer fixture-ticket" || ticket == "Bearer revoked");
            assert_eq!(headers[header::CONTENT_LENGTH], "3");
            assert_eq!(headers["x-meowwave-source-id"], "fixture-source");
            assert_eq!(headers["x-meowwave-duration-ms"], "1000");
            assert_eq!(
                headers["x-meowwave-sha256"],
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            );
            assert_eq!(body.as_ref(), b"abc");
            if ticket == "Bearer revoked" {
                StatusCode::CONFLICT
            } else {
                StatusCode::NO_CONTENT
            }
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
    let revoked = Destination {
        endpoint: destination.endpoint.clone(),
        ticket: "revoked".into(),
    };
    assert_eq!(
        upload_file(
            &revoked,
            &file,
            3,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "fixture-source",
            1000,
        )
        .await,
        Err(Failure::Cancelled)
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

fn synthetic_wav() -> Vec<u8> {
    // One second of silence, mono 8 kHz, signed 16-bit PCM.
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&16_036_u32.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&8_000_u32.to_le_bytes());
    wav.extend_from_slice(&16_000_u32.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&16_000_u32.to_le_bytes());
    wav.resize(16_044, 0);
    wav
}

#[derive(Default)]
struct FixtureControl {
    used: std::sync::Mutex<std::collections::HashSet<String>>,
    rejected: std::sync::Mutex<Vec<String>>,
    completed: std::sync::Mutex<Vec<Value>>,
    failed: std::sync::Mutex<Vec<Value>>,
}

fn verify_owner(headers: &HeaderMap, input: &Value) {
    assert_eq!(headers[header::AUTHORIZATION], "Bearer owner-fixture");
    assert_eq!(input["generation"], 1);
}

fn verify_lease(input: &Value) {
    assert_eq!(input["generation"], 1);
    assert_eq!(input["fence"], 2);
    assert_eq!(input["policy_revision"], 7);
}

fn fixture_control(state: Arc<FixtureControl>) -> axum::Router {
    use axum::{extract::State, routing::post, Json};

    axum::Router::new()
        .route(
            "/v1/storage/download/receive",
            post(
                |State(state): State<Arc<FixtureControl>>,
                 headers: HeaderMap,
                 Json(input): Json<Value>| async move {
                    verify_owner(&headers, &input);
                    let ticket = input["ticket"].as_str().unwrap();
                    if ticket == "revoked" || !state.used.lock().unwrap().insert(ticket.to_owned())
                    {
                        state.rejected.lock().unwrap().push(ticket.to_owned());
                        return (StatusCode::CONFLICT, Json(json!({})));
                    }
                    (
                        StatusCode::OK,
                        Json(json!({
                            "job_id": ticket,
                            "fence": 2,
                            "policy_revision": 7,
                            "disk_budget_bytes": 1_000_000,
                        })),
                    )
                },
            ),
        )
        .route(
            "/v1/storage/jobs/describe",
            post(|headers: HeaderMap, Json(input): Json<Value>| async move {
                verify_owner(&headers, &input);
                verify_lease(&input);
                Json(json!({
                    "kind": "audio",
                    "title": "Synthetic silence",
                    "duration_ms": 1000,
                    "sources": [{
                        "id": "fixture-source",
                        "provider": "youtube",
                        "external_key": "fixture0000",
                        "observed_duration_ms": 1000
                    }]
                }))
            }),
        )
        .route(
            "/v1/storage/jobs/renew",
            post(|headers: HeaderMap, Json(input): Json<Value>| async move {
                verify_owner(&headers, &input);
                verify_lease(&input);
                Json(json!({"lease_until": 100000}))
            }),
        )
        .route(
            "/v1/storage/jobs/complete",
            post(
                |State(state): State<Arc<FixtureControl>>,
                 headers: HeaderMap,
                 Json(input): Json<Value>| async move {
                    verify_owner(&headers, &input["lease"]);
                    verify_lease(&input["lease"]);
                    state.completed.lock().unwrap().push(input);
                    Json(json!({"asset_id": "fixture-asset"}))
                },
            ),
        )
        .route(
            "/v1/storage/jobs/fail",
            post(
                |State(state): State<Arc<FixtureControl>>,
                 headers: HeaderMap,
                 Json(input): Json<Value>| async move {
                    verify_owner(&headers, &input);
                    assert_eq!(input["fence"], 2);
                    state.failed.lock().unwrap().push(input);
                    Json(json!({"status": "retry"}))
                },
            ),
        )
        .with_state(state)
}

#[tokio::test]
#[ignore = "requires FFprobe; run by the Storage transfer CI step"]
async fn two_node_upload_remeasures_and_persists_only_verified_audio() {
    use crate::{connection, hash_file};

    let control = Arc::new(FixtureControl::default());
    let control_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let control_endpoint = format!("http://{}", control_listener.local_addr().unwrap());
    let app = fixture_control(Arc::clone(&control));
    let control_server = tokio::spawn(async move {
        axum::serve(control_listener, app).await.unwrap();
    });

    let owner_root = tempfile::tempdir().unwrap();
    let worker_root = tempfile::tempdir().unwrap();
    let storage = Arc::new(
        Storage::open(owner_root.path(), 1_000_000, 0)
            .await
            .unwrap(),
    );
    let credentials = Arc::new(Credentials {
        node_id: storage.node_id().to_owned(),
        server: control_endpoint,
        credential: "owner-fixture".into(),
        generation: 1,
        read_public_key: String::new(),
    });
    let client = connection::client().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let receiver = Arc::clone(&storage);
    let receiver_credentials = Arc::clone(&credentials);
    let receiver_client = client.clone();
    let app = axum::Router::new().route(
        "/v1/objects/audio/download",
        axum::routing::put(move |headers: HeaderMap, body: Body| {
            let storage = Arc::clone(&receiver);
            let credentials = Arc::clone(&receiver_credentials);
            let client = receiver_client.clone();
            async move {
                storage
                    .upload_download(&client, &credentials, headers, body)
                    .await
            }
        }),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let file = worker_root.path().join("synthetic.wav");
    let bytes = synthetic_wav();
    tokio::fs::write(&file, &bytes).await.unwrap();
    let (digest, size) = hash_file(&mut std::fs::File::open(&file).unwrap()).unwrap();

    // A revoked ticket cannot initiate a write. Incorrect bytes cannot be
    // published even if a fresh ticket has already transferred the lease.
    for (ticket, supplied_digest, expected) in [
        ("revoked", digest.clone(), Err(Failure::Cancelled)),
        ("corrupt", "a".repeat(64), Err(Failure::InvalidMedia)),
        ("valid", digest.clone(), Ok(())),
        ("valid", digest.clone(), Err(Failure::Cancelled)),
    ] {
        let destination = Destination {
            endpoint: endpoint.clone(),
            ticket: ticket.into(),
        };
        let actual = upload_file(
            &destination,
            &file,
            size,
            &supplied_digest,
            "fixture-source",
            1000,
        )
        .await;
        if expected == Err(Failure::Cancelled) {
            // HTTP/1 can close the connection with an unread streaming body.
            // If the peer's 409 races the remaining PUT bytes, the sender may
            // receive a transport error rather than the response status.
            // In either case it must fail; the owner must reject *before*
            // reading or writing bytes. Verify that contract independently
            // with a body that panics if polled.
            assert!(
                matches!(actual, Err(Failure::Cancelled | Failure::Network)),
                "rejected ticket {ticket}: {actual:?}"
            );
            let mut headers = HeaderMap::new();
            headers.insert(
                header::AUTHORIZATION,
                format!("Bearer {ticket}").parse().unwrap(),
            );
            headers.insert(header::CONTENT_LENGTH, size.to_string().parse().unwrap());
            headers.insert("x-meowwave-sha256", supplied_digest.parse().unwrap());
            headers.insert("x-meowwave-duration-ms", "1000".parse().unwrap());
            headers.insert("x-meowwave-source-id", "fixture-source".parse().unwrap());
            let unreadable = Body::from_stream(futures_util::stream::poll_fn::<
                std::result::Result<axum::body::Bytes, std::io::Error>,
                _,
            >(|_| {
                panic!("a revoked or replayed ticket must not read the body")
            }));
            let rejected_before = control.rejected.lock().unwrap().len();
            assert_eq!(
                storage
                    .upload_download(&client, &credentials, headers, unreadable)
                    .await,
                StatusCode::CONFLICT,
                "rejected ticket {ticket}"
            );
            assert!(control.rejected.lock().unwrap()[rejected_before..]
                .iter()
                .any(|value| value == ticket));
        } else {
            assert_eq!(actual, expected, "ticket {ticket}");
        }
    }

    let completed = control.completed.lock().unwrap().clone();
    assert_eq!(completed.len(), 1);
    let published = &completed[0];
    assert_eq!(published["lease"]["job_id"], "valid");
    assert_eq!(published["digest"], digest);
    assert_eq!(published["size_bytes"], size);
    assert_eq!(published["media"]["container"], "wav");
    assert_eq!(published["media"]["codec"], "pcm_s16le");
    assert_eq!(published["media"]["duration_ms"], 1000);
    assert_eq!(published["media"]["sample_rate"], 8000);
    assert_eq!(published["media"]["stream_bitrate"], 128000);
    let failed = control.failed.lock().unwrap().clone();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["job_id"], "corrupt");
    assert_eq!(failed[0]["error_code"], "INVALID_MEDIA");

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM staged_objects")
        .fetch_one(&storage.database)
        .await
        .unwrap();
    assert_eq!(count, 1);
    let state: String = sqlx::query_scalar("SELECT state FROM staged_objects WHERE digest = ?")
        .bind(&digest)
        .fetch_one(&storage.database)
        .await
        .unwrap();
    assert_eq!(state, "verified_bytes");
    let stored = storage.object_path("audio", &digest).await.unwrap();
    assert_eq!(tokio::fs::read(stored).await.unwrap(), bytes);
    assert_eq!(
        std::fs::read_dir(owner_root.path().join("temporary"))
            .unwrap()
            .count(),
        0
    );
    server.abort();
    control_server.abort();
    let _ = server.await;
    let _ = control_server.await;
    storage.database.close().await;
}
