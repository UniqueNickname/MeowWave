use super::*;

#[tokio::test]
async fn download_claim_returns_the_job_a_ticket_and_the_builtin_endpoint() {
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
        Some("Worker"),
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
    queue_audio_job(&database, "job-a", "track-a", "youtube").await;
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
    assert_eq!(claimed["job"]["id"], "job-a");
    assert_eq!(claimed["policy_revision"], 2);
    assert_eq!(claimed["download"]["endpoint"], "https://storage.local/");
    let ticket = claimed["download"]["ticket"].as_str().unwrap();
    assert!(ticket.starts_with("mw-storage-v1."));
    let (node_id, running, fence): (String, String, i64) =
        sqlx::query_as("SELECT node_id, status, fence FROM storage_jobs WHERE id = 'job-a'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(node_id, worker.to_string());
    assert_eq!(running, "running");
    assert_eq!(fence, 1);
    // An empty queue answers with nulls instead of a ticket.
    let (status, empty) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&worker_credential),
        None,
        Some(&json!({"generation": 1, "policy_revision": 2})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(empty["job"].is_null());
}

#[tokio::test]
async fn download_claim_without_a_builtin_node_conflicts() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let worker = Uuid::new_v4();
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
        beat(&router, &worker_credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    queue_audio_job(&database, "job-a", "track-a", "youtube").await;
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/download/claim",
            Some(&worker_credential),
            None,
            Some(&json!({"generation": 1, "policy_revision": 2})),
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
}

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
    queue_audio_job(&database, "job-a", "track-a", "youtube").await;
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
}

#[tokio::test]
async fn download_receive_rejects_unknown_and_reused_tickets() {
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
    queue_audio_job(&database, "job-a", "track-a", "youtube").await;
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
    let receive = "/v1/storage/download/receive";
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            receive,
            Some(&builtin_credential),
            None,
            Some(&json!({"generation": 1, "ticket": "mw-storage-v1.bogus"})),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    // A worker cannot publish bytes to itself, or move ownership to another node.
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            receive,
            Some(&worker_credential),
            None,
            Some(&json!({"generation": 1, "ticket": ticket})),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let other = Uuid::new_v4();
    let other_credential = paired_node(
        &router,
        &owner,
        other,
        "https://other-storage.local",
        None,
        None,
    )
    .await;
    assert_eq!(
        beat(&router, &other_credential, 1, None).await,
        StatusCode::OK
    );
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            receive,
            Some(&other_credential),
            None,
            Some(&json!({"generation": 1, "ticket": ticket})),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            receive,
            Some(&builtin_credential),
            None,
            Some(&json!({"generation": 1, "ticket": ticket})),
        )
        .await
        .0,
        StatusCode::OK
    );
    // The fence moved on: the reused ticket no longer matches the job.
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            receive,
            Some(&builtin_credential),
            None,
            Some(&json!({"generation": 1, "ticket": ticket})),
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn worker_without_usable_sources_does_not_consume_a_job() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let worker = Uuid::new_v4();
    let credential = paired_node(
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
        beat(&router, &credential, 1, Some(json!({"sources": []}))).await,
        StatusCode::OK
    );
    queue_audio_job(&database, "job-a", "track-a", "youtube").await;
    let (status, reply) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&credential),
        None,
        Some(&json!({"generation": 1, "policy_revision": 2})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(reply["job"].is_null());
    let attempt: i64 = sqlx::query_scalar("SELECT attempt FROM storage_jobs WHERE id='job-a'")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(attempt, 0);
}
