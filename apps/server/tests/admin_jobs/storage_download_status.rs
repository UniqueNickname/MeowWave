use super::*;

#[tokio::test]
async fn a_new_download_from_another_user_resumes_cancelled_audio() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let recording = Uuid::new_v4().to_string();
    queue_audio_job(&database, "paused", &recording, "youtube").await;
    create_user(&router, &owner, "OtherListener").await;
    let user = login(&router, "OtherListener", "a replacement synthetic password").await;
    let other = user["access_token"].as_str().unwrap();
    let first = Uuid::new_v4();
    for (token, op, seq, expected) in [
        (owner.as_str(), first, 1, "queued"),
        (owner.as_str(), first, 1, "cancelled"),
        (other, Uuid::new_v4(), 1, "queued"),
    ] {
        let (status, _) = call_key(
            &router,
            Method::POST,
            "/v1/sync/push",
            Some(token),
            None,
            Some(
                &json!({"operations":[{"local_seq":seq,"op_id":op,"kind":"storage_audio",
                "entity_id":recording,"base_version":0,"payload":{"action":"explicit"}}]}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let path = format!("/v1/storage/downloads/{first}");
        let (_, reply) = call_key(&router, Method::GET, &path, Some(&owner), None, None).await;
        assert_eq!(reply["job"]["status"], expected);
        if op == first && expected == "queued" {
            let (status, _) = call_key(
                &router,
                Method::POST,
                "/v1/admin/storage/jobs/cancel",
                Some(&owner),
                Some(Uuid::new_v4()),
                Some(&json!({"job_id":"paused"})),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
        }
    }
}

#[tokio::test]
async fn explicit_download_status_is_scoped_to_its_durable_device_operation() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let recording = Uuid::new_v4().to_string();
    queue_audio_job(&database, "download-status", &recording, "youtube").await;
    let op_id = Uuid::new_v4();
    let (status, result) = call_key(
        &router,
        Method::POST,
        "/v1/sync/push",
        Some(&owner),
        None,
        Some(
            &json!({"operations":[{"local_seq":1,"op_id":op_id,"kind":"storage_audio",
        "entity_id":recording,"base_version":0,"payload":{"action":"explicit"}}]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(matches!(
        result["receipts"][0]["status"].as_str(),
        Some("applied" | "duplicate")
    ));
    let path = format!("/v1/storage/downloads/{op_id}");
    let (_, reply) = call_key(&router, Method::GET, &path, Some(&owner), None, None).await;
    assert_eq!(reply["job"]["status"], "queued");
    let other = owner_token(&router).await;
    let (_, reply) = call_key(&router, Method::GET, &path, Some(&other), None, None).await;
    assert!(reply["job"].is_null());
    create_user(&router, &owner, "OtherListener").await;
    let other_user = login(&router, "OtherListener", "a replacement synthetic password").await;
    let other_user = other_user["access_token"].as_str().unwrap();
    for code in ["AUTH_REQUIRED", "MONOCHROME_AUTH_REQUIRED"] {
        sqlx::query(
            "UPDATE storage_jobs SET status='failed',error_code=? WHERE id='download-status'",
        )
        .bind(code)
        .execute(&database)
        .await
        .unwrap();
        let (_, reply) = call_key(&router, Method::GET, &path, Some(&owner), None, None).await;
        assert_eq!(reply["job"], json!({"status":"failed","error_code":code}));
        for unrelated in [other.as_str(), other_user] {
            let (_, reply) =
                call_key(&router, Method::GET, &path, Some(unrelated), None, None).await;
            assert!(reply["job"].is_null());
            let (_, batch) = call_key(
                &router,
                Method::POST,
                "/v1/storage/downloads/status",
                Some(unrelated),
                None,
                Some(&json!({"op_ids":[op_id]})),
            )
            .await;
            assert_eq!(batch["jobs"], json!({}));
        }
    }
}

#[tokio::test]
async fn manual_youtube_selection_is_fenced_and_only_youtube_workers_can_claim() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let builtin = Uuid::new_v4();
    let worker = Uuid::new_v4();
    let wrong = Uuid::new_v4();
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
        "https://worker.local",
        Some("external"),
        None,
    )
    .await;
    let wrong_credential = paired_node(
        &router,
        &owner,
        wrong,
        "https://other.local",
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
    assert_eq!(
        beat(
            &router,
            &wrong_credential,
            1,
            Some(json!({"ffprobe":true,"ytdlp":true,"sources":["soundcloud"]}))
        )
        .await,
        StatusCode::OK
    );
    let recording = Uuid::new_v4().to_string();
    queue_audio_job(&database, "manual-job", &recording, "youtube").await;
    sqlx::query("UPDATE recording_sources SET provider='soundcloud',external_key='123456' WHERE recording_id=?")
        .bind(&recording).execute(&database).await.unwrap();
    sqlx::query("UPDATE recordings SET duration_ms=1000 WHERE id=?")
        .bind(&recording)
        .execute(&database)
        .await
        .unwrap();
    let (status, before) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&wrong_credential),
        None,
        Some(&json!({"generation":1,"policy_revision":2})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(before["job"]["id"], "manual-job");
    let op_id = Uuid::new_v4();
    let (_, receipt) = call_key(&router,Method::POST,"/v1/sync/push",Some(&owner),None,
        Some(&json!({"operations":[{"local_seq":1,"op_id":op_id,"kind":"storage_audio","entity_id":recording,"base_version":0,
        "payload":{"action":"manual_youtube","youtube_id":"synthetic01","ignore_duration":true}}]}))).await;
    assert_eq!(receipt["receipts"][0]["status"], "applied");
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM recording_sources WHERE provider='youtube' AND external_key='synthetic01'").fetch_one(&database).await.unwrap();
    assert_eq!(count, 0);
    let (_, wrong_claim) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&wrong_credential),
        None,
        Some(&json!({"generation":1,"policy_revision":2})),
    )
    .await;
    assert!(wrong_claim["job"].is_null());
    let (status, chosen) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&worker_credential),
        None,
        Some(&json!({"generation":1,"policy_revision":2})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(chosen["job"]["id"], "manual-job");
    let lease = json!({"generation":1,"policy_revision":2,"job_id":"manual-job","fence":chosen["job"]["fence"]});
    let (_, described) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/describe",
        Some(&worker_credential),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(described["manual_youtube_id"], "synthetic01");
    assert_eq!(described["manual_ignore_duration"], true);
    assert_eq!(described["sources"], json!([]));
    let progress = json!({"lease":lease,"provider":"youtube","stage":"downloading","bytes":4096});
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/progress",
            Some(&wrong_credential),
            None,
            Some(&progress)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/progress",
            Some(&worker_credential),
            None,
            Some(&progress)
        )
        .await
        .0,
        StatusCode::OK
    );
    let path = format!("/v1/storage/downloads/{op_id}");
    let (_, status) = call_key(&router, Method::GET, &path, Some(&owner), None, None).await;
    assert_eq!(
        status["job"],
        json!({"status":"running","error_code":null,"provider":"youtube","stage":"downloading","bytes":4096})
    );
    let payload = json!({"op_ids":[op_id,Uuid::new_v4()]});
    let (_, batch) = call_key(
        &router,
        Method::POST,
        "/v1/storage/downloads/status",
        Some(&owner),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(batch["jobs"].as_object().unwrap().len(), 1);
    assert_eq!(batch["jobs"][op_id.to_string()], status["job"]);
    let other = owner_token(&router).await;
    let (_, batch) = call_key(
        &router,
        Method::POST,
        "/v1/storage/downloads/status",
        Some(&other),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(batch["jobs"], json!({}));
    let mut registration = json!({"lease":lease,"candidate":{"provider":"youtube","external_id":"synthetic02","title":"Synthetic fixture"},"measured_duration_ms":12000});
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/register-source",
            Some(&worker_credential),
            None,
            Some(&registration)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    registration["candidate"]["external_id"] = json!("synthetic01");
    let (status, registered) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/register-source",
        Some(&worker_credential),
        None,
        Some(&registration),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(registered["source_id"].is_string());
    let (status, received) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/receive",
        Some(&builtin_credential),
        None,
        Some(&json!({"generation":1,"ticket":chosen["download"]["ticket"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/progress",
            Some(&worker_credential),
            None,
            Some(&progress)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (_, status) = call_key(&router, Method::GET, &path, Some(&owner), None, None).await;
    assert_eq!(status["job"], json!({"status":"running","error_code":null}));
    let owner_progress = json!({"lease":{"generation":1,"policy_revision":2,"job_id":"manual-job","fence":received["fence"]},"provider":"youtube","stage":"verifying","bytes":192044});
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/progress",
            Some(&builtin_credential),
            None,
            Some(&owner_progress)
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, status) = call_key(&router, Method::GET, &path, Some(&owner), None, None).await;
    assert_eq!(status["job"]["stage"], "verifying");
    let completion = json!({"lease":{"generation":1,"policy_revision":2,"job_id":"manual-job","fence":received["fence"]},
        "digest":"e".repeat(64),"size_bytes":192044,"provenance":"synthetic fixture",
        "media":{"kind":"audio","source_id":registered["source_id"],"container":"wav","codec":"pcm_s16le","bitrate":128000,"sample_rate":8000,"bit_depth":16,"stream_bitrate":128000,"duration_ms":12000}});
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/complete",
            Some(&builtin_credential),
            None,
            Some(&completion)
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn duplicate_current_liked_intent_keeps_its_private_status_after_migration() {
    let dir = tempfile::tempdir().unwrap();
    let (database, router) = setup(dir.path()).await;
    let owner = owner_token(&router).await;
    let recording = Uuid::new_v4().to_string();
    queue_audio_job(&database, "liked-current", &recording, "youtube").await;
    let device: String = sqlx::query_scalar("SELECT id FROM devices LIMIT 1")
        .fetch_one(&database)
        .await
        .unwrap();
    let (_,reply)=call_key(&router,Method::POST,"/v1/sync/push",Some(&owner),None,
        Some(&json!({"operations":[{"local_seq":1,"op_id":Uuid::new_v4(),"kind":"storage_audio","entity_id":device,"base_version":0,
        "payload":{"action":"policy","generation":1,"enabled":true}}]}))).await;
    assert_eq!(reply["receipts"][0]["status"], "applied");
    for seq in [2, 3] {
        let op = Uuid::new_v4();
        let (_,reply)=call_key(&router,Method::POST,"/v1/sync/push",Some(&owner),None,
            Some(&json!({"operations":[{"local_seq":seq,"op_id":op,"kind":"storage_audio","entity_id":recording,"base_version":0,
            "payload":{"action":"liked","generation":1}}]}))).await;
        assert!(matches!(
            reply["receipts"][0]["status"].as_str(),
            Some("applied" | "duplicate")
        ));
        let (_, status) = call_key(
            &router,
            Method::GET,
            &format!("/v1/storage/downloads/{op}"),
            Some(&owner),
            None,
            None,
        )
        .await;
        assert_eq!(status["job"]["status"], "queued");
    }
}

#[path = "android_preferences.rs"]
mod android_preferences;
