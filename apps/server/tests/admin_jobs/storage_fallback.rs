use super::*;

#[tokio::test]
async fn storage_fallback_recovers_terminal_job_and_rejects_replay_and_other_device() {
    fallback_roundtrip(None).await;
}

#[tokio::test]
async fn imported_label_survives_storage_and_is_scoped_to_the_uploading_account() {
    fallback_roundtrip(Some("Monochrome")).await;
}

async fn fallback_roundtrip(import_label: Option<&str>) {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let recording = Uuid::new_v4().to_string();
    let (_, pairing) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/pairings",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"node_id": node, "endpoint": "https://storage.example"})),
    )
    .await;
    let (status, paired) = call_key(
        &router,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&json!({"node_id": node, "token": pairing["token"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let credential = paired["credential"].as_str().unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(credential),
        None,
        Some(&json!({"generation":1,"disk_total_bytes":10000,"disk_free_bytes":9000})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision,duration_ms)
         VALUES (?, 'Track','track','studio',0,1,1000)",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO storage_recording_intents VALUES (?,0)")
        .bind(&recording)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled=1")
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE storage_jobs SET status='failed',attempt=6,error_code='SOURCE_UNAVAILABLE'
         WHERE recording_id=?",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    super::storage_diagnostics::flacora_descriptor(&database, &recording).await;
    let request = json!({"after_job":""});
    let next = "/v1/storage/fallback/next";
    let (status, result) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(result["grant"].is_null());
    sqlx::query(
        "INSERT INTO device_availability
         SELECT user_id,device_id,?,'available',1,0 FROM sessions LIMIT 1",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    // A queued job with a live local copy must not be acquired externally.
    sqlx::query(
        "UPDATE storage_jobs SET status='queued',attempt=0,error_code=NULL WHERE recording_id=?",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    let normal_claim = "/v1/storage/jobs/claim";
    let (revision,): (i64,) = sqlx::query_as("SELECT revision FROM storage_policy")
        .fetch_one(&database)
        .await
        .unwrap();
    let normal_input = json!({"generation":1,"policy_revision":revision,"kind":"resolve"});
    let (status, regular) = call_key(
        &router,
        Method::POST,
        normal_claim,
        Some(credential),
        None,
        Some(&normal_input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(regular["job"].is_null());
    let (_, queued) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(queued["grant"]["recording_id"], recording);
    super::storage_diagnostics::assert_transient(&router, &owner, &queued["grant"]["job_id"]).await;
    let unavailable = json!({"after_job":"","unavailable_job":queued["grant"]["job_id"],"unavailable_reason":"network_connect"});
    let (_, skipped) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&unavailable),
    )
    .await;
    assert!(skipped["grant"].is_null());
    super::storage_diagnostics::assert_deferred(&router, &owner, &queued["grant"]["job_id"]).await;
    let (status, regular) = call_key(
        &router,
        Method::POST,
        normal_claim,
        Some(credential),
        None,
        Some(&normal_input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(regular["job"]["recording_id"], recording);
    // A previous external failure remains eligible once a local copy returns.
    sqlx::query(
        "UPDATE storage_jobs SET status='failed',attempt=6,error_code='SOURCE_UNAVAILABLE',
         node_id=NULL,lease_until=NULL,lease_generation=NULL,next_attempt_at=0 WHERE recording_id=?",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("DELETE FROM storage_client_upload_skips")
        .execute(&database)
        .await
        .unwrap();
    let other = owner_token(&router).await;
    let (_, result) = call_key(
        &router,
        Method::POST,
        next,
        Some(&other),
        None,
        Some(&request),
    )
    .await;
    assert!(result["grant"].is_null());
    let (_, result) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(result["grant"]["recording_id"], recording);
    let input = json!({"generation":1,"ticket":result["grant"]["ticket"],
        "digest":"a".repeat(64),"size_bytes":3,"duration_ms":15000});
    let claim = "/v1/storage/jobs/fallback-claim";
    let job = json!({"job_id":result["grant"]["job_id"]});
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/jobs/cancel",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&job),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call_key(
        &router,
        Method::POST,
        claim,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Simulate a fresh external attempt following explicit owner retry.
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/jobs/retry",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&job),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query(
        "UPDATE storage_jobs SET status='failed',attempt=6,fence=fence+1,
         error_code='SOURCE_UNAVAILABLE' WHERE recording_id=?",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        claim,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, result) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    let input = json!({"generation":1,"ticket":result["grant"]["ticket"],
        "digest":"a".repeat(64),"size_bytes":3,"duration_ms":15000});
    let (status, _) = call_key(
        &router,
        Method::POST,
        claim,
        Some(&owner),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    super::storage_read::assert_claim_disabled(&router, &database, claim, credential, &input).await;
    let (status, leased) = match import_label {
        Some(label) => {
            super::storage_read::claim_import_label(&router, claim, credential, &input, label).await
        }
        None => {
            super::storage_read::claim_with_fixture_origin(&router, claim, credential, &input).await
        }
    };
    assert_eq!(status, StatusCode::OK);
    super::storage_diagnostics::assert_transferring(&router, &owner, &leased["job_id"]).await;
    let (status, _) = call_key(
        &router,
        Method::POST,
        claim,
        Some(credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut payload = json!({
        "lease":{"generation":1,"policy_revision":leased["policy_revision"],
                 "job_id":leased["job_id"],"fence":leased["fence"]},
        "digest":"a".repeat(64),"size_bytes":3,
        "provenance":"configured authorized library; verified managed client copy",
        "media":{"kind":"audio","source_id":null,"container":"m4a","codec":"aac",
                 "bitrate":128000,"sample_rate":44100,"duration_ms":1000}
    });
    let complete = "/v1/storage/jobs/complete";
    payload["media"]["duration_ms"] = json!(1000);
    let (status, _) = call_key(
        &router,
        Method::POST,
        complete,
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    payload["media"]["duration_ms"] = json!(15000);
    payload["digest"] = json!("b".repeat(64));
    let (status, _) = call_key(
        &router,
        Method::POST,
        complete,
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    payload["digest"] = json!("a".repeat(64));
    let (status, first) = call_key(
        &router,
        Method::POST,
        complete,
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, replay) = call_key(
        &router,
        Method::POST,
        complete,
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first, replay);
    if let Some(label) = import_label {
        super::storage_read::assert_import_label_scoped(
            &router, &database, &owner, &other, &recording, label,
        )
        .await;
    } else {
        super::storage_read::assert_fallback_origin(&router, &owner, &recording).await;
    }
    let status: String = sqlx::query_scalar("SELECT status FROM storage_jobs WHERE id=?")
        .bind(leased["job_id"].as_str().unwrap())
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(status, "completed");
    let (_, result) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    assert!(result["grant"].is_null());

    // The local track also creates its preferred release artwork intent,
    // even without an explicit album like. Recover a hidden terminal failure.
    let release = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO release_groups (id,title,sort_key,type,date_precision,created_at)
         VALUES ('local-cover-group','Cover','cover','album','unknown',0)",
    )
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO releases (id,group_id,title,date_precision,revision)
         VALUES (?,'local-cover-group','Cover','unknown',1)",
    )
    .bind(&release)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO release_tracks VALUES (?,1,1,?)")
        .bind(&release)
        .bind(&recording)
        .execute(&database)
        .await
        .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(credential),
        None,
        Some(&json!({"generation":1,"disk_total_bytes":10000,"disk_free_bytes":9000})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let artwork_job: String = sqlx::query_scalar(
        "UPDATE storage_jobs SET status='failed',attempt=6,error_code='SOURCE_UNAVAILABLE',
         history_hidden=1 WHERE release_id=? AND kind='artwork' RETURNING id",
    )
    .bind(&release)
    .fetch_one(&database)
    .await
    .unwrap();
    let (_, reply) = call_key(
        &router,
        Method::POST,
        next,
        Some(&other),
        None,
        Some(&request),
    )
    .await;
    assert!(reply["grant"].is_null());
    let (_, reply) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(reply["grant"]["job_id"], artwork_job);
    assert_eq!(reply["grant"]["release_id"], release);
    let mut image_claim = json!({"generation":1,"ticket":reply["grant"]["ticket"],
        "digest":"c".repeat(64),"size_bytes":3,"duration_ms":1000});
    let (status, _) = call_key(
        &router,
        Method::POST,
        claim,
        Some(credential),
        None,
        Some(&image_claim),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    image_claim["duration_ms"] = json!(0);
    let (status, leased) = call_key(
        &router,
        Method::POST,
        claim,
        Some(credential),
        None,
        Some(&image_claim),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut image = json!({
        "lease":{"generation":1,"policy_revision":leased["policy_revision"],
                 "job_id":leased["job_id"],"fence":leased["fence"]},
        "digest":"d".repeat(64),"size_bytes":3,
        "provenance":"configured authorized library; verified managed client copy",
        "media":{"kind":"artwork","mime_type":"image/png","width":1,"height":1}
    });
    let (status, _) = call_key(
        &router,
        Method::POST,
        complete,
        Some(credential),
        None,
        Some(&image),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    image["digest"] = json!("c".repeat(64));
    let (status, _) = call_key(
        &router,
        Method::POST,
        complete,
        Some(credential),
        None,
        Some(&image),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let completed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_jobs WHERE status='completed' AND (recording_id=? OR release_id=?)",
    )
    .bind(&recording)
    .bind(&release)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(completed, 2);
    let (_, reply) = call_key(
        &router,
        Method::POST,
        next,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    assert!(reply["grant"].is_null());
}
