use super::*;

async fn prepare() -> (tempfile::TempDir, SqlitePool, Router, String, String) {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let credential = paired_node(
        &router,
        &owner,
        Uuid::new_v4(),
        "https://storage.example",
        None,
        None,
    )
    .await;
    policy(&database, 2, 1).await;
    assert_eq!(
        beat(&router, &credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    queue_audio_job(&database, "job-wait", "track-wait", "youtube").await;
    // The initial search remains possible without a registered descriptor.
    sqlx::raw_sql(
        "DELETE FROM recording_sources WHERE recording_id='track-wait';
         UPDATE recordings SET duration_ms=1000 WHERE id='track-wait';
         INSERT INTO artists (id,name,sort_key,created_at)
         VALUES ('artist-wait','Synthetic Artist','synthetic artist',0);
         INSERT INTO recording_credits VALUES ('track-wait',0,'artist-wait','credited');",
    )
    .execute(&database)
    .await
    .unwrap();
    (directory, database, router, owner, credential)
}

async fn claim(router: &Router, credential: &str) -> Value {
    let (status, result) = call_key(
        router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(credential),
        None,
        Some(&json!({"generation":1,"policy_revision":2,"kind":"audio"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    result["job"].clone()
}

async fn fail(router: &Router, credential: &str, fence: i64, code: &str) -> Value {
    let (status, result) = call_key(
        router, Method::POST, "/v1/storage/jobs/fail", Some(credential), None,
        Some(&json!({"generation":1,"job_id":"job-wait","fence":fence,"error_code":code,"retryable":true})),
    ).await;
    assert_eq!(status, StatusCode::OK);
    result
}

#[tokio::test]
async fn source_wait_initial_search_then_verified_source_wakes_same_job() {
    let (_directory, database, router, owner, credential) = prepare().await;
    let first = claim(&router, &credential).await;
    assert_eq!(first["id"], "job-wait");
    assert_eq!(first["attempt"], 1);
    let response = fail(&router, &credential, 1, "WAITING_FOR_SOURCE").await;
    assert_eq!(response, json!({"status":"retry","next_attempt_at":0}));
    // Lost acknowledgement replays the original report, not a second attempt.
    assert_eq!(
        fail(&router, &credential, 1, "WAITING_FOR_SOURCE").await,
        response
    );
    for _ in 0..2 {
        assert_eq!(
            beat(&router, &credential, 1, Some(worker_capabilities())).await,
            StatusCode::OK
        );
        assert!(claim(&router, &credential).await.is_null());
    }
    let (_, queue) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/queue",
        Some(&owner),
        None,
        None,
    )
    .await;
    let waiting = queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "job-wait")
        .unwrap();
    assert_eq!(waiting["error_code"], "WAITING_FOR_SOURCE");
    assert_eq!(waiting["attempt"], 0);
    // Metadata-only source registration alone is insufficient to wake it.
    sqlx::query(
        "INSERT INTO recording_sources (id,recording_id,provider,external_key)
        VALUES ('src-wait','track-wait','youtube','syntheticxx')",
    )
    .execute(&database)
    .await
    .unwrap();
    assert!(claim(&router, &credential).await.is_null());
    sqlx::query(
        "INSERT INTO storage_source_observations(source_id,duration_ms,observed_at)
        VALUES ('src-wait',1000,1)",
    )
    .execute(&database)
    .await
    .unwrap();
    let second = claim(&router, &credential).await;
    assert_eq!(second["id"], "job-wait");
    assert_eq!(second["attempt"], 1);
    assert_eq!(second["fence"], 2);
    let row: (bool, Option<String>) = sqlx::query_as(
        "SELECT waiting_for_source,error_code FROM storage_jobs WHERE id='job-wait'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(row, (false, None));
    // A real transient transport failure retains the backoff.
    let network = fail(&router, &credential, 2, "NETWORK").await;
    assert_eq!(network["status"], "retry");
    assert!(network["next_attempt_at"].as_i64().unwrap() > 0);
}

#[tokio::test]
async fn source_wait_accepts_authorized_local_copy_and_owner_retry() {
    let (_directory, database, router, owner, credential) = prepare().await;
    assert_eq!(claim(&router, &credential).await["id"], "job-wait");
    fail(&router, &credential, 1, "WAITING_FOR_SOURCE").await;
    // Retry is a deliberate action, and it resets the wait gate.
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/admin/storage/jobs/retry",
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&json!({"job_id":"job-wait"}))
        )
        .await
        .0,
        StatusCode::OK
    );
    let state: (String, bool, Option<String>) = sqlx::query_as(
        "SELECT status,waiting_for_source,error_code FROM storage_jobs WHERE id='job-wait'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(state, ("queued".into(), false, None));
    // The next explicit search can again exhaust without a source.
    assert_eq!(claim(&router, &credential).await["id"], "job-wait");
    fail(&router, &credential, 2, "WAITING_FOR_SOURCE").await;

    let next = "/v1/storage/fallback/next";
    let (_, first) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&json!({"after_job":""})),
    )
    .await;
    assert!(first["grant"].is_null());
    sqlx::query(
        "INSERT INTO device_availability
        SELECT user_id,device_id,'track-wait','available',1,0 FROM sessions LIMIT 1",
    )
    .execute(&database)
    .await
    .unwrap();
    let (_, offered) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&json!({"after_job":""})),
    )
    .await;
    assert_eq!(offered["grant"]["job_id"], "job-wait");
    assert!(claim(&router, &credential).await.is_null());
    let digest = "a".repeat(64);
    let input = json!({"generation":1,"ticket":offered["grant"]["ticket"],"digest":digest,"size_bytes":3,"duration_ms":1000});
    let (status, leased) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/fallback-claim",
        Some(&credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(leased["job_id"], "job-wait");
    assert_eq!(leased["fence"], 3);
    let waiting: bool =
        sqlx::query_scalar("SELECT waiting_for_source FROM storage_jobs WHERE id='job-wait'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert!(waiting);
    let request = json!({
        "lease":{"generation":1,"policy_revision":leased["policy_revision"],"job_id":leased["job_id"],"fence":leased["fence"]},
        "digest":digest,"size_bytes":3,
        "provenance":"configured authorized library; verified managed client copy",
        "media":{"kind":"audio","source_id":null,"container":"m4a","codec":"aac",
                 "bitrate":128000,"sample_rate":44100,"duration_ms":1000}
    });
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/complete",
        Some(&credential),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ready: (String, bool, Option<String>) = sqlx::query_as(
        "SELECT status,waiting_for_source,error_code FROM storage_jobs WHERE id='job-wait'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(ready, ("completed".into(), false, None));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_audio_objects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 1);
    let (_, result) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&json!({"after_job":""})),
    )
    .await;
    assert!(result["grant"].is_null());
}

#[tokio::test]
async fn source_wait_historical_failures_do_not_mask_new_or_completed_jobs() {
    let (_directory, database, router, owner, credential) = prepare().await;
    assert_eq!(claim(&router, &credential).await["id"], "job-wait");
    fail(&router, &credential, 1, "NETWORK").await;
    let (_, failed_nodes) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/nodes",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(failed_nodes["items"][0]["last_error_code"], "NETWORK");
    sqlx::raw_sql(
        "UPDATE storage_jobs SET status='failed',attempt=6 WHERE id='job-wait';
       INSERT INTO storage_jobs(id,recording_id,kind,created_at)
       VALUES ('replacement','track-wait','resolve',1);",
    )
    .execute(&database)
    .await
    .unwrap();
    let (_, queue) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/queue",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(queue["counts"]["failed"], 0);
    assert!(queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["id"] != "job-wait"));
    let (_, nodes) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/nodes",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert!(nodes["items"][0]["last_error_code"].is_null());
    sqlx::query("UPDATE storage_jobs SET status='completed' WHERE id='replacement'")
        .execute(&database)
        .await
        .unwrap();
    let (_, queue) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/queue",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(queue["counts"]["failed"], 0);
    assert_eq!(queue["counts"]["completed"], 1);
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_job_reports WHERE job_id='job-wait'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(receipts, 1);
}

#[tokio::test]
async fn source_wait_legacy_no_source_exhaustion_does_not_restart_on_reconnect() {
    let (_directory, database, router, _owner, credential) = prepare().await;
    let first = claim(&router, &credential).await;
    assert_eq!(first["id"], "job-wait");
    sqlx::query("UPDATE storage_jobs SET attempt=6 WHERE id='job-wait'")
        .execute(&database)
        .await
        .unwrap();
    let parked = fail(&router, &credential, 1, "SOURCE_UNAVAILABLE").await;
    assert_eq!(parked, json!({"status":"retry","next_attempt_at":0}));
    // A catch-up heartbeat with changed revision cannot create another job.
    policy(&database, 3, 1).await;
    assert_eq!(
        beat(&router, &credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_jobs WHERE recording_id='track-wait'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(count, 1);
}
