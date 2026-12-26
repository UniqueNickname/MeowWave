use super::*;

#[tokio::test]
async fn online_only_bytes_are_fenced_separate_and_promoted_without_external_claim() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let builtin = Uuid::new_v4();
    let worker = Uuid::new_v4();
    let receiver = paired_node(
        &router,
        &owner,
        builtin,
        "https://storage.local",
        None,
        None,
    )
    .await;
    let external = paired_node(
        &router,
        &owner,
        worker,
        "https://worker.local",
        Some("external"),
        None,
    )
    .await;
    policy(&database, 2, 1).await;
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled=0")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        beat(
            &router,
            &receiver,
            1,
            Some(json!({"ffprobe":true,"sources":[]}))
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        beat(&router, &external, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    sqlx::query("UPDATE storage_nodes SET preferred=1 WHERE id=?")
        .bind(worker.to_string())
        .execute(&database)
        .await
        .unwrap();
    let recording = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision,duration_ms)
       VALUES (?,'Synthetic cache','synthetic cache','original',0,1,1000)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    let source = format!("src-{recording}");
    sqlx::query(
        "INSERT INTO recording_sources (id,recording_id,provider,external_key)
        VALUES (?,?,'youtube','SYNTHCACHE1')",
    )
    .bind(&source)
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    let input = json!({"recording_id":recording});
    for _ in 0..2 {
        let (status, reply) = call_key(
            &router,
            Method::POST,
            "/v1/storage/playback-ticket",
            Some(&owner),
            None,
            Some(&input),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(reply["grant"].is_null());
        assert_eq!(reply["pending"], true);
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_jobs WHERE quality_profile='playback'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(count, 1);
    let authorized: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_authorized_audio")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(authorized, 0);

    let claim = json!({"generation":1,"policy_revision":2});
    let (status, claimed) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&external),
        None,
        Some(&claim),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(claimed["job"]["quality_profile"], "playback");
    let (status, received) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/receive",
        Some(&receiver),
        None,
        Some(&json!({"generation":1,"ticket":claimed["download"]["ticket"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lease = json!({"generation":1,"policy_revision":2,"job_id":received["job_id"],"fence":received["fence"]});
    let (status, description) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/describe",
        Some(&receiver),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(description["cache_policy"]["limit_bytes"].as_i64().unwrap() > 0);
    let digest = "d".repeat(64);
    let mut payload = json!({"lease":lease,"digest":digest,"size_bytes":16044,"provenance":"synthetic cache fixture",
        "media":{"kind":"audio","source_id":source,"container":"wav","codec":"pcm_s16le","bitrate":128000,
         "sample_rate":8000,"bit_depth":16,"stream_bitrate":128000,"duration_ms":1000}});
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/complete",
            Some(&receiver),
            None,
            Some(&payload)
        )
        .await
        .0,
        StatusCode::OK
    );
    let permanent: i64 = sqlx::query_scalar("SELECT count(*) FROM audio_assets")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(permanent, 0);
    let cached: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_cache_entries")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(cached, 1);
    let (_, plain) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read-ticket",
        Some(&owner),
        None,
        Some(&input),
    )
    .await;
    assert!(plain["grant"].is_null());
    let (_, reply) = call_key(
        &router,
        Method::POST,
        "/v1/storage/playback-ticket",
        Some(&owner),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(reply["grant"]["storage_class"], "cache");
    assert_eq!(reply["grant"]["object_key"], digest);
    assert_eq!(reply["grant"]["origin"]["external_key"], "SYNTHCACHE1");
    let (status, authorized) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read/authorize",
        Some(&receiver),
        None,
        Some(&json!({"generation":1,"object_key":digest,"ticket":reply["grant"]["ticket"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(authorized["size_bytes"], 16044);
    let evict = json!({"generation":1,"digest":digest});
    let (_, reply) = call_key(
        &router,
        Method::POST,
        "/v1/storage/cache/evict",
        Some(&receiver),
        None,
        Some(&evict),
    )
    .await;
    assert_eq!(reply["evicted"], false);

    // Explicit collection demand is separate. Despite the preferred external
    // worker and receiver having no native sources, the cached owner claims it.
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled=1")
        .execute(&database)
        .await
        .unwrap();
    let (status,pushed)=call_key(&router,Method::POST,"/v1/sync/push",Some(&owner),None,Some(&json!({"operations":[{
        "local_seq":1,"op_id":Uuid::new_v4(),"kind":"storage_audio","entity_id":recording,"base_version":0,
        "payload":{"action":"explicit"}
    }]}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pushed["receipts"][0]["status"], "applied");
    let (_, blocked) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&external),
        None,
        Some(&claim),
    )
    .await;
    assert!(blocked["job"].is_null());
    let (status, owned) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(&receiver),
        None,
        Some(&json!({"generation":1,"policy_revision":2,"kind":"resolve"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(owned["job"]["quality_profile"], "original");
    let lease = json!({"generation":1,"policy_revision":2,"job_id":owned["job"]["id"],"fence":owned["job"]["fence"]});
    let (_, description) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/describe",
        Some(&receiver),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(description["cache_candidate"]["digest"], digest);
    assert!(description["cache_policy"].is_null());
    payload["lease"] = lease;
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/complete",
            Some(&receiver),
            None,
            Some(&payload)
        )
        .await
        .0,
        StatusCode::OK
    );

    sqlx::query("UPDATE storage_cache_entries SET protected_until=0,expires_at=0")
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("DELETE FROM storage_online_requests")
        .execute(&database)
        .await
        .unwrap();
    let (_, reply) = call_key(
        &router,
        Method::POST,
        "/v1/storage/cache/evict",
        Some(&receiver),
        None,
        Some(&evict),
    )
    .await;
    assert_eq!(reply["evicted"], true);
    let (_, permanent) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read-ticket",
        Some(&owner),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(permanent["grant"]["object_key"], digest);
    assert!(permanent["grant"]["storage_class"].is_null());
}

#[tokio::test]
async fn cancelling_playback_does_not_cancel_or_block_permanent_collection_jobs() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let recording = Uuid::new_v4().to_string();
    queue_audio_job(&database, "permanent", &recording, "youtube").await;
    sqlx::query(
        "INSERT INTO storage_jobs(id,recording_id,kind,quality_profile,status,priority,created_at)
      VALUES('cache-job',?,'resolve','playback','queued',100,0)",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/jobs/cancel",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"job_id":"cache-job"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rows:Vec<(String,String,Option<String>)>=sqlx::query_as(
        "SELECT id,status,error_code FROM storage_jobs WHERE id IN ('cache-job','permanent') ORDER BY id")
        .fetch_all(&database).await.unwrap();
    assert_eq!(
        rows,
        vec![
            (
                "cache-job".into(),
                "cancelled".into(),
                Some("CACHE_REQUEST_CANCELLED".into())
            ),
            ("permanent".into(), "queued".into(), None),
        ]
    );
}

#[tokio::test]
async fn next_track_prefetch_does_not_replace_current_online_demand() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let [first, next] = [Uuid::new_v4(), Uuid::new_v4()];
    for id in [first, next] {
        sqlx::query("INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision,duration_ms) VALUES(?,'Fixture','fixture','original',0,1,1000)")
            .bind(id.to_string()).execute(&database).await.unwrap();
    }
    for (recording, prefetch) in [(first, false), (next, true)] {
        let (status, reply) = call_key(
            &router,
            Method::POST,
            "/v1/storage/playback-ticket",
            Some(&owner),
            None,
            Some(&json!({"recording_id":recording,"prefetch":prefetch})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(reply["pending"].as_bool().unwrap());
    }
    let slots: Vec<(i64, String)> = sqlx::query_as(
        "SELECT position,recording_id FROM storage_online_requests ORDER BY position",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(slots, vec![(0, first.to_string()), (1, next.to_string())]);
    let jobs:Vec<(String,i64)> = sqlx::query_as("SELECT recording_id,priority FROM storage_jobs WHERE quality_profile='playback' ORDER BY priority DESC")
        .fetch_all(&database).await.unwrap();
    assert_eq!(jobs, vec![(first.to_string(), 100), (next.to_string(), 80)]);
    sqlx::query(
        "UPDATE storage_jobs SET status='retry', error_code='AUTH_REQUIRED' WHERE recording_id=?",
    )
    .bind(first.to_string())
    .execute(&database)
    .await
    .unwrap();
    let (_, reply) = call_key(
        &router,
        Method::POST,
        "/v1/storage/playback-ticket",
        Some(&owner),
        None,
        Some(&json!({"recording_id":first})),
    )
    .await;
    assert_eq!(reply["error_code"], "AUTH_REQUIRED");
    let (_, reply) = call_key(
        &router,
        Method::POST,
        "/v1/storage/playback-ticket",
        Some(&owner),
        None,
        Some(&json!({"recording_id":next})),
    )
    .await;
    assert_eq!(reply["pending"], true);
    let promoted: i64 =
        sqlx::query_scalar("SELECT priority FROM storage_jobs WHERE recording_id=?")
            .bind(next.to_string())
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(promoted, 100);
}
