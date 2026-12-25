use super::*;

#[tokio::test]
async fn download_receive_reassigns_the_job_to_the_builtin_node() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let builtin = Uuid::new_v4();
    let worker = Uuid::new_v4();
    let builtin_credential = paired_node(
        &router,
        &owner,
        builtin,
        "https://storage.local",
        None,
        None,
    )
    .await;
    let worker_credential = paired_node(
        &router,
        &owner,
        worker,
        "https://worker.example",
        Some("external"),
        None,
    )
    .await;
    policy(&database, 2, 1).await;
    assert_eq!(
        beat(&router, &builtin_credential, 1, None).await,
        StatusCode::OK
    );
    assert_eq!(
        beat(&router, &worker_credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    let recording = Uuid::new_v4().to_string();
    queue_audio_job(&database, "job-a", &recording, "youtube").await;
    sqlx::query("UPDATE recordings SET duration_ms=1000 WHERE id=?")
        .bind(&recording)
        .execute(&database)
        .await
        .unwrap();
    let (status, claimed) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&worker_credential),
        None,
        Some(&json!({"generation": 1, "policy_revision": 2})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ticket = claimed["download"]["ticket"].as_str().unwrap().to_owned();
    let (status, received) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/receive",
        Some(&builtin_credential),
        None,
        Some(&json!({"generation": 1, "ticket": ticket})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(received["job_id"], "job-a");
    assert_eq!(received["fence"], 2);
    assert_eq!(received["policy_revision"], 2);
    assert_eq!(received["disk_budget_bytes"], 80_000_000_000_i64);
    let (node_id, running, fence, generation): (String, String, i64, i64) = sqlx::query_as(
        "SELECT node_id, status, fence, lease_generation FROM storage_jobs WHERE id = 'job-a'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(node_id, builtin.to_string());
    assert_eq!(running, "running");
    assert_eq!(fence, 2);
    assert_eq!(generation, 1);

    // A worker's original lease and the receiver's stale fence cannot publish.
    // Only the owning Storage with the replacement fence creates a read grant.
    let digest = "c".repeat(64);
    let mut payload = json!({
        "lease": {"generation": 1, "policy_revision": 2, "job_id": "job-a", "fence": 1},
        "digest": digest,
        "size_bytes": 16044,
        "provenance": "synthetic transfer fixture",
        "media": {"kind": "audio", "source_id": format!("src-{recording}"),
            "container": "wav", "codec": "pcm_s16le", "bitrate": 128000,
            "sample_rate": 8000, "bit_depth": 16, "stream_bitrate": 128000, "duration_ms": 1000}
    });
    let complete = "/v1/storage/jobs/complete";
    for (credential, expected) in [
        (&worker_credential, StatusCode::FORBIDDEN),
        (&builtin_credential, StatusCode::CONFLICT),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::POST,
                complete,
                Some(credential),
                None,
                Some(&payload)
            )
            .await
            .0,
            expected
        );
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_objects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);
    payload["lease"]["fence"] = json!(2);
    payload["media"]["stream_bitrate"] = json!(999999);
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            complete,
            Some(&builtin_credential),
            None,
            Some(&payload)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let measurements: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_audio_stream_measurements")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(measurements, 0);
    payload["media"]["stream_bitrate"] = json!(128000);
    let (status, asset) = call_key(
        &router,
        Method::POST,
        complete,
        Some(&builtin_credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, read) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read-ticket",
        Some(&owner),
        None,
        Some(&json!({"recording_id": recording})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let linked: String = sqlx::query_scalar("SELECT asset_id FROM storage_audio_objects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(asset["asset_id"], linked);
    let bitrate: i64 = sqlx::query_scalar(
        "SELECT bitrate FROM storage_audio_stream_measurements WHERE asset_id=?",
    )
    .bind(&linked)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(bitrate, 128000);
    assert_eq!(read["grant"]["endpoint"], "https://storage.local/");
    assert_eq!(read["grant"]["object_key"], digest);
    assert_eq!(read["grant"]["size_bytes"], 16044);
    assert_eq!(read["grant"]["mime_type"], "audio/wav");
    let (node_id, status): (String, String) =
        sqlx::query_as("SELECT node_id, status FROM storage_objects")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(node_id, builtin.to_string());
    assert_eq!(status, "ready");
}
