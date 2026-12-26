use super::*;

#[tokio::test]
async fn storage_lease_is_policy_gated_fenced_and_retry_receipt_is_durable() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let (_, pairing) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/pairings",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"node_id": node, "endpoint": "https://storage.example"})),
    )
    .await;
    let (_, paired) = call_key(
        &router,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&json!({"node_id": node, "token": pairing["token"]})),
    )
    .await;
    let credential = paired["credential"].as_str().unwrap();
    let heartbeat = json!({
        "generation": 1, "disk_total_bytes": 10000, "disk_free_bytes": 9000
    });
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(credential),
        None,
        Some(&heartbeat),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::raw_sql(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('track', 'Track', 'track', 'studio', 0, 1);
         INSERT INTO storage_recording_intents VALUES ('track', 0);",
    )
    .execute(&database)
    .await
    .unwrap();
    let path = "/v1/storage/jobs/claim";
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled = 0, revision = 3")
        .execute(&database)
        .await
        .unwrap();
    let mut input = json!({"generation": 1, "policy_revision": 3, "kind": "resolve"});
    let (status, body) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["job"].is_null());

    sqlx::query("UPDATE storage_policy SET auto_fill_enabled = 1, revision = 4")
        .execute(&database)
        .await
        .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    input["policy_revision"] = json!(4);
    sqlx::raw_sql(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES ('already-shared','Shared','shared','original',0,1);
         INSERT INTO storage_manual_requests VALUES ('already-shared',0);
         INSERT INTO storage_jobs (id,recording_id,kind,created_at,status,priority,error_code)
         VALUES ('already-shared','already-shared','resolve',0,'retry',100,'SOURCE_UNAVAILABLE');
         INSERT INTO audio_assets (id,recording_id,sha256,size_bytes,container,codec,duration_ms,verification_state)
         VALUES ('shared','already-shared',lower(hex(zeroblob(32))),42,'flac','flac',1000,'verified');
         INSERT INTO storage_asset_permissions VALUES ('shared','audio','test',1);
         INSERT INTO storage_objects
         SELECT id,lower(hex(zeroblob(32))),42,generation,'ready',1 FROM storage_nodes;
         INSERT INTO storage_audio_objects
         SELECT 'shared',id,lower(hex(zeroblob(32))) FROM storage_nodes;",
    )
    .execute(&database)
    .await
    .unwrap();
    let (status, first) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = first["job"]["id"].as_str().unwrap();
    assert_ne!(id, "already-shared");
    let shared: (String, Option<String>) =
        sqlx::query_as("SELECT status,error_code FROM storage_jobs WHERE id='already-shared'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(shared, ("completed".into(), None));
    assert_eq!(first["job"]["fence"], 1);
    let (_, second) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert!(second["job"].is_null());
    let source_stats = "/v1/storage/jobs/source-statistics";
    let mut sample = json!({
        "job_id": id, "generation": 1, "fence": 1,
        "samples": [
            {"provider":"youtube","outcome":"timeout","elapsed_ms":50},
            {"provider":"soundcloud","outcome":"unavailable","elapsed_ms":60},
            {"provider":"hitmos_fm","outcome":"disabled","elapsed_ms":0},
            {"provider":"bandcamp","outcome":"mismatch","elapsed_ms":70},
            {"provider":"netease","outcome":"authentication","elapsed_ms":80}
        ],
    });
    for _ in 0..2 {
        let (status, _) = call_key(
            &router,
            Method::POST,
            source_stats,
            Some(credential),
            None,
            Some(&sample),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, queue) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/queue",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let job = queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(
        job["diagnostics"]["source_attempts"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(job["diagnostics"]["local_state"], "no_reported_copy");
    assert!(job["diagnostics"]["local_reason"].is_null());
    sample["fence"] = json!(2);
    let (status, _) = call_key(
        &router,
        Method::POST,
        source_stats,
        Some(credential),
        None,
        Some(&sample),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, stats) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/source-statistics",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stats["operations"]["youtube"]["download"]["attempts"], 1);
    assert_eq!(
        stats["operations"]["youtube"]["download"]["last_error"],
        "timeout"
    );
    assert!(!stats.to_string().contains(id));

    let mut lease = json!({"job_id": id, "generation": 1, "policy_revision": 4, "fence": 1});
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/renew",
        Some(credential),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    sqlx::query("UPDATE storage_jobs SET lease_until = 0 WHERE id = ?")
        .bind(id)
        .execute(&database)
        .await
        .unwrap();
    let (_, body) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert!(body["job"].is_null());
    sqlx::query("UPDATE storage_jobs SET next_attempt_at = 0 WHERE id = ?")
        .bind(id)
        .execute(&database)
        .await
        .unwrap();
    let (_, body) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(body["job"]["fence"], 2);
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/renew",
        Some(credential),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    lease["fence"] = json!(2);

    sqlx::query("UPDATE storage_policy SET auto_fill_enabled = 0, revision = 5")
        .execute(&database)
        .await
        .unwrap();
    lease["policy_revision"] = json!(5);
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/renew",
        Some(credential),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut report = json!({
        "job_id": id, "generation": 1, "fence": 1, "error_code": "NETWORK", "retryable": true
    });
    let report_path = "/v1/storage/jobs/fail";
    let (status, _) = call_key(
        &router,
        Method::POST,
        report_path,
        Some(credential),
        None,
        Some(&report),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    report["fence"] = json!(2);
    let (status, result) = call_key(
        &router,
        Method::POST,
        report_path,
        Some(credential),
        None,
        Some(&report),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["status"], "retry");
    let (status, replay) = call_key(
        &router,
        Method::POST,
        report_path,
        Some(credential),
        None,
        Some(&report),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result, replay);
    report["retryable"] = json!(false);
    let (status, _) = call_key(
        &router,
        Method::POST,
        report_path,
        Some(credential),
        None,
        Some(&report),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn owner_can_remove_job_and_retry_explicitly() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    sqlx::raw_sql(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('track', 'Track', 'track', 'studio', 0, 1);
         INSERT INTO storage_recording_intents VALUES ('track', 0);",
    )
    .execute(&database)
    .await
    .unwrap();
    let id: String = sqlx::query_scalar("SELECT id FROM storage_jobs")
        .fetch_one(&database)
        .await
        .unwrap();
    let body = json!({"job_id": id});
    let path = "/v1/admin/storage/jobs/cancel";
    let key = Uuid::new_v4();
    let (status, _) = call_key(&router, Method::POST, path, None, Some(key), Some(&body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for _ in 0..2 {
        let (status, _) = call_key(
            &router,
            Method::POST,
            path,
            Some(&owner),
            Some(key),
            Some(&body),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let status: String = sqlx::query_scalar("SELECT status FROM storage_jobs")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/batches",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"scope": "all_intents"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let active: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_jobs WHERE status = 'queued'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(active, 0);
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/jobs/retry",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let status: String = sqlx::query_scalar("SELECT status FROM storage_jobs")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(status, "queued");
}

#[tokio::test]
async fn storage_failure_codes_preserve_diagnostics_and_retry_policy() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let (_, pairing) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/pairings",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"node_id": node, "endpoint": "https://storage.example"})),
    )
    .await;
    let (_, paired) = call_key(
        &router,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&json!({"node_id": node, "token": pairing["token"]})),
    )
    .await;
    let credential = paired["credential"].as_str().unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(credential),
        None,
        Some(&json!({"generation": 1, "disk_total_bytes": 10000, "disk_free_bytes": 9000})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::raw_sql(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES ('track','Track','track','studio',0,1);
         INSERT INTO storage_recording_intents VALUES ('track',0);
         UPDATE storage_policy SET auto_fill_enabled=1,revision=4;",
    )
    .execute(&database)
    .await
    .unwrap();
    for (code, retryable, expected) in [
        ("DISK_FULL", true, "retry"),
        ("IO_ERROR", true, "retry"),
        ("DATABASE_ERROR", true, "retry"),
        ("MONOCHROME_AUTH_REQUIRED", true, "retry"),
        ("PERMISSION_DENIED", false, "failed"),
    ] {
        let (status, body) = call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/claim",
            Some(credential),
            None,
            Some(&json!({"generation":1,"policy_revision":4,"kind":"resolve"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let job = &body["job"];
        assert!(!job.is_null());
        let report = json!({
            "generation":1,"job_id":job["id"],"fence":job["fence"],
            "error_code":code,"retryable":retryable
        });
        let (status, result) = call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/fail",
            Some(credential),
            None,
            Some(&report),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["status"], expected);
        let stored: (String, String) =
            sqlx::query_as("SELECT error_code,status FROM storage_jobs WHERE id=?")
                .bind(job["id"].as_str().unwrap())
                .fetch_one(&database)
                .await
                .unwrap();
        assert_eq!(stored, (code.into(), expected.into()));
        let (status, replay) = call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/fail",
            Some(credential),
            None,
            Some(&report),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(replay, result);
        sqlx::query("UPDATE storage_jobs SET next_attempt_at=0 WHERE id=?")
            .bind(job["id"].as_str().unwrap())
            .execute(&database)
            .await
            .unwrap();
    }
}
