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

    // A deliberate desktop quality request has no candidate digest. It queues
    // a separate job against the current ready asset, even though a copy exists.
    let improvement_ops = [Uuid::new_v4(), Uuid::new_v4()];
    for (index, expected) in ["applied", "duplicate"].into_iter().enumerate() {
        let op_id = improvement_ops[index];
        let (status, reply) = call_key(
            &router,
            Method::POST,
            "/v1/sync/push",
            Some(&owner),
            None,
            Some(&json!({"operations":[{
                "op_id":op_id,"local_seq":index+1,"kind":"storage_audio",
                "entity_id":recording,"base_version":0,"payload":{"action":"improve_quality"}
            }]})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(reply["receipts"][0]["status"], expected);
        let (status, current) = call_key(
            &router,
            Method::GET,
            &format!("/v1/storage/improvements/{op_id}"),
            Some(&owner),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(current["job"]["status"], "queued");
        assert!(current["job"]["error_code"].is_null());
    }
    let alternate = owner_token(&router).await;
    let (status, foreign) = call_key(
        &router,
        Method::GET,
        &format!("/v1/storage/improvements/{}", improvement_ops[0]),
        Some(&alternate),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(foreign["job"].is_null());
    let (quality_profile, priority): (String, i64) =
        sqlx::query_as("SELECT quality_profile,priority FROM storage_jobs WHERE status='queued'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(quality_profile, format!("improve:{linked}"));
    assert_eq!(priority, 10);
    let (status, improved) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&worker_credential),
        None,
        Some(&json!({"generation":1,"policy_revision":2})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let job = &improved["job"];
    assert_eq!(job["quality_profile"], quality_profile);
    let lease = json!({"generation":1,"policy_revision":2,"job_id":job["id"],"fence":job["fence"]});
    let (status, description) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/describe",
        Some(&worker_credential),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(description["quality_baseline"]["asset_id"], linked);
    assert_eq!(description["quality_baseline"]["digest"], digest);
    assert_eq!(description["quality_baseline"]["quality"]["bit_depth"], 16);
    let (status, takeover) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/receive",
        Some(&builtin_credential),
        None,
        Some(&json!({"generation":1,"ticket":improved["download"]["ticket"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    payload["lease"] = json!({"generation":1,"policy_revision":2,
        "job_id":takeover["job_id"],"fence":takeover["fence"]});
    payload["digest"] = json!("d".repeat(64));
    // A different digest alone is not a quality improvement.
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
        StatusCode::CONFLICT
    );
    let (status, still_ready) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read-ticket",
        Some(&owner),
        None,
        Some(&json!({"recording_id":recording})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(still_ready["grant"]["object_key"], digest);

    // Another verified asset may arrive while the Worker is searching.
    // Publication must compare against that current best, not just its snapshot.
    let concurrent_asset = Uuid::new_v4().to_string();
    let concurrent_digest = "e".repeat(64);
    sqlx::query(
        "INSERT INTO audio_assets(id,recording_id,originating_source_id,sha256,size_bytes,
         container,codec,bitrate,sample_rate,duration_ms,verification_state,provenance)
         SELECT ?,recording_id,originating_source_id,?,24044,container,codec,192000,12000,
           duration_ms,verification_state,provenance FROM audio_assets WHERE id=?",
    )
    .bind(&concurrent_asset)
    .bind(&concurrent_digest)
    .bind(&linked)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO storage_objects VALUES (?,?,24044,1,'ready',1)")
        .bind(builtin.to_string())
        .bind(&concurrent_digest)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO storage_audio_objects VALUES (?,?,?)")
        .bind(&concurrent_asset)
        .bind(builtin.to_string())
        .bind(&concurrent_digest)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO storage_asset_permissions VALUES (?,'audio','synthetic fixture',1)")
        .bind(&concurrent_asset)
        .execute(&database)
        .await
        .unwrap();
    payload["media"]["sample_rate"] = json!(11000);
    payload["media"]["bitrate"] = json!(176000);
    payload["media"]["stream_bitrate"] = json!(176000);
    payload["size_bytes"] = json!(22044);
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
        StatusCode::CONFLICT
    );
    payload["media"]["sample_rate"] = json!(16000);
    payload["media"]["bitrate"] = json!(256000);
    payload["media"]["stream_bitrate"] = json!(256000);
    payload["size_bytes"] = json!(32044);
    let (status, published) = call_key(
        &router,
        Method::POST,
        complete,
        Some(&builtin_credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(published["asset_id"], linked);
    let (status, upgraded_read) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read-ticket",
        Some(&owner),
        None,
        Some(&json!({"recording_id": recording})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(upgraded_read["grant"]["object_key"], payload["digest"]);
    let ready: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_objects WHERE status='ready'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(ready, 3, "old copies must not be deleted");
    for op_id in improvement_ops {
        let (status, current) = call_key(
            &router,
            Method::GET,
            &format!("/v1/storage/improvements/{op_id}"),
            Some(&owner),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(current["job"]["status"], "completed");
        assert!(current["job"]["error_code"].is_null());
    }
}
