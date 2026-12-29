use super::*;

#[tokio::test]
async fn local_import_fences_external_work_and_accepts_only_original_digest() {
    check_upgrade(false, ("flac", "flac", 44100)).await;
}

#[tokio::test]
async fn imported_flac_supersedes_even_higher_rate_wav_for_another_device() {
    check_upgrade(true, ("wav", "pcm_s16le", 192000)).await;
}

#[tokio::test]
async fn imported_flac_does_not_displace_a_better_flac() {
    check_upgrade(true, ("flac", "flac", 192000)).await;
}

async fn check_upgrade(imported: bool, (container, codec, rate): (&str, &str, i64)) {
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
        Some(&json!({"node_id":node,"endpoint":"https://storage.example"})),
    )
    .await;
    let (status, paired) = call_key(
        &router,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&json!({"node_id":node,"token":pairing["token"]})),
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
        VALUES (?,'Track','track','studio',0,1,1000)",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    let operation = |seq, payload| {
        json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":seq,
        "kind":"storage_audio","entity_id":recording,"base_version":0,"payload":payload}]})
    };
    let (status, response) = call_key(
        &router,
        Method::POST,
        "/v1/sync/push",
        Some(&owner),
        None,
        Some(&operation(1, json!({"action":"explicit"}))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["receipts"][0]["status"], "applied");
    let revision: i64 = sqlx::query_scalar("SELECT revision FROM storage_policy")
        .fetch_one(&database)
        .await
        .unwrap();
    let ordinary = json!({"generation":1,"policy_revision":revision,"kind":"resolve"});
    let (status, old) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(credential),
        None,
        Some(&ordinary),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(old["job"]["recording_id"], recording);
    // Discovery-only import already has the provider's album title, but
    // has not created a release_tracks link or a downloaded source observation.
    sqlx::query("INSERT INTO metadata_evidence (id,kind,entity_id,field,value,origin,confidence,observed_at)
         VALUES (?,'recording',?,'metadata',?,'monochrome',1,1)")
        .bind(Uuid::new_v4().to_string())
        .bind(&recording)
        .bind(json!({"album_title":"TURN OVER","album_id":"mc-a-123"}).to_string())
        .execute(&database).await.unwrap();
    let digest = "a".repeat(64);
    let (status, response) = call_key(
        &router,
        Method::POST,
        "/v1/sync/push",
        Some(&owner),
        None,
        Some(&operation(
            2,
            json!({"action":"local_import","digest":digest}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["receipts"][0]["status"], "applied");
    let (status,renewed) = call_key(&router,Method::POST,"/v1/storage/jobs/renew",Some(credential),None,
        Some(&json!({"generation":1,"policy_revision":revision,"job_id":old["job"]["id"],"fence":old["job"]["fence"]}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{renewed}");
    // No availability/presence report has arrived yet, even an aged job
    // remains reserved for the importing device rather than a network worker.
    sqlx::query("UPDATE storage_jobs SET created_at=0")
        .execute(&database)
        .await
        .unwrap();
    let (status, regular) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(credential),
        None,
        Some(&ordinary),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(regular["job"].is_null());
    let next = json!({"after_job":""});
    let other = owner_token(&router).await;
    let (_, unavailable) = call_key(
        &router,
        Method::POST,
        "/v1/storage/fallback/next",
        Some(&other),
        None,
        Some(&next),
    )
    .await;
    assert!(unavailable["grant"].is_null());
    let (_, offered) = call_key(
        &router,
        Method::POST,
        "/v1/storage/fallback/next",
        Some(&owner),
        None,
        Some(&next),
    )
    .await;
    assert_eq!(offered["grant"]["recording_id"], recording);
    let claim = |digest| {
        json!({"generation":1,"ticket":offered["grant"]["ticket"],"digest":digest,
        "size_bytes":3,"duration_ms":1000})
    };
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/fallback-claim",
        Some(credential),
        None,
        Some(&claim("b".repeat(64))),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, lease) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/fallback-claim",
        Some(credential),
        None,
        Some(&claim(digest.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, described) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/describe",
        Some(credential),
        None,
        Some(
            &json!({"generation":1,"policy_revision":lease["policy_revision"],
            "job_id":lease["job_id"],"fence":lease["fence"]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(described["placement"]["album"], "TURN OVER");
    let (status,_) = call_key(&router,Method::POST,"/v1/storage/jobs/complete",Some(credential),None,
        Some(&json!({"lease":{"generation":1,"policy_revision":lease["policy_revision"],"job_id":lease["job_id"],"fence":lease["fence"]},
        "digest":digest,"size_bytes":3,"provenance":"configured authorized library; verified managed client copy",
        "media":{"kind":"audio","source_id":null,"container":container,"codec":codec,"bitrate":1000000,"sample_rate":rate,"duration_ms":1000}}))).await;
    assert_eq!(status, StatusCode::OK);
    let saved: String = sqlx::query_scalar("SELECT sha256 FROM audio_assets WHERE recording_id=?")
        .bind(&recording)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(saved, digest);

    // An explicit upgrade queues the exact new digest even while the old
    // copy remains ready and readable. Ordinary local import stays unchanged.
    let upgraded = "c".repeat(64);
    let (_, response) = call_key(
        &router,
        Method::POST,
        "/v1/sync/push",
        Some(&owner),
        None,
        Some(&operation(
            3,
            json!({"action":"quality_upgrade","digest":upgraded}),
        )),
    )
    .await;
    assert_eq!(response["receipts"][0]["status"], "applied");
    let (_, before) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read-ticket",
        Some(&owner),
        None,
        Some(&json!({"recording_id":recording})),
    )
    .await;
    assert_eq!(before["grant"]["object_key"], digest);
    let (_, unavailable) = call_key(
        &router,
        Method::POST,
        "/v1/storage/fallback/next",
        Some(&other),
        None,
        Some(&next),
    )
    .await;
    assert!(unavailable["grant"].is_null());
    let (_, offered) = call_key(
        &router,
        Method::POST,
        "/v1/storage/fallback/next",
        Some(&owner),
        None,
        Some(&next),
    )
    .await;
    assert_eq!(offered["grant"]["recording_id"], recording);
    let claim = |digest| json!({"generation":1,"ticket":offered["grant"]["ticket"],"digest":digest,"size_bytes":4,"duration_ms":1000});
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/fallback-claim",
        Some(credential),
        None,
        Some(&claim("d".repeat(64))),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, lease) = call_with_header(
        &router,
        Method::POST,
        "/v1/storage/jobs/fallback-claim",
        Some(credential),
        None,
        Some(&claim(upgraded.clone())),
        imported.then_some((
            meowwave_native_music::audio_provenance::LOCAL_FILE_HEADER,
            "1",
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status,_) = call_key(&router,Method::POST,"/v1/storage/jobs/complete",Some(credential),None,
        Some(&json!({"lease":{"generation":1,"policy_revision":lease["policy_revision"],"job_id":lease["job_id"],"fence":lease["fence"]},
        "digest":upgraded,"size_bytes":4,"provenance":"configured authorized library; verified managed client copy",
        "media":{"kind":"audio","source_id":null,"container":"flac","codec":"flac","bitrate":1500000,"sample_rate":96000,"bit_depth":24,"duration_ms":1000}}))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, after) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read-ticket",
        Some(if imported { &other } else { &owner }),
        None,
        Some(&json!({"recording_id":recording})),
    )
    .await;
    assert_eq!(after["grant"]["mime_type"], "audio/flac");
    if container == "flac" && rate > 96000 {
        assert_eq!(after["grant"]["object_key"], digest);
    } else {
        assert_eq!(after["grant"]["object_key"], upgraded);
        assert_eq!(after["grant"]["local_file"], imported);
        assert_eq!(after["grant"]["measured_audio"]["bit_depth"], 24);
    }
    let ready: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_objects WHERE status='ready' AND object_key IN (?,?)",
    )
    .bind(&digest)
    .bind(&upgraded)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(ready, 2);
    let (_, replay) = call_key(
        &router,
        Method::POST,
        "/v1/sync/push",
        Some(&owner),
        None,
        Some(&operation(
            4,
            json!({"action":"quality_upgrade","digest":upgraded}),
        )),
    )
    .await;
    assert_eq!(replay["receipts"][0]["status"], "duplicate");
    let (_, no_more) = call_key(
        &router,
        Method::POST,
        "/v1/storage/fallback/next",
        Some(&owner),
        None,
        Some(&next),
    )
    .await;
    assert!(no_more["grant"].is_null());
}
