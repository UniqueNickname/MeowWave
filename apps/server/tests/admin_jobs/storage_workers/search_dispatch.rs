use super::*;

#[tokio::test]
async fn preferred_search_worker_reserves_descriptorless_jobs_only_with_usable_sources() {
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
    policy(&database, 2, 2).await;
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            &format!("/v1/admin/storage/nodes/{worker}"),
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&json!({"preferred": true})),
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    queue_audio_job(&database, "job-search", "track-search", "youtube").await;
    sqlx::raw_sql(
        "DELETE FROM recording_sources WHERE recording_id='track-search';
         UPDATE recordings SET duration_ms=1000 WHERE id='track-search';
         INSERT INTO artists (id,name,sort_key,created_at)
         VALUES ('artist-search','Synthetic Artist','synthetic artist',0);
         INSERT INTO recording_credits VALUES ('track-search',0,'artist-search','credited');",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        beat(&router, &builtin_credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    assert_eq!(
        beat(&router, &worker_credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    let local = json!({"generation":1,"policy_revision":2,"kind":"audio"});
    let external = json!({"generation":1,"policy_revision":2});
    let (status, blocked) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(&builtin_credential),
        None,
        Some(&local),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(blocked["job"].is_null());

    // A node whose dependency has disappeared must not reserve OR claim it.
    assert_eq!(
        beat(
            &router,
            &worker_credential,
            1,
            Some(json!({
                "ffprobe":true,"ytdlp":false,"sources":["youtube"]
            }))
        )
        .await,
        StatusCode::OK
    );
    let (status, unavailable) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&worker_credential),
        None,
        Some(&external),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(unavailable["job"].is_null());
    let (status, fallback) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(&builtin_credential),
        None,
        Some(&local),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fallback["job"]["id"], "job-search");

    // A modern Storage with no downloader can still own the audio; the
    // external Worker claims a second independently searchable recording.
    queue_audio_job(&database, "job-next", "track-next", "youtube").await;
    sqlx::raw_sql(
        "DELETE FROM recording_sources WHERE recording_id='track-next';
         UPDATE recordings SET duration_ms=1000 WHERE id='track-next';
         INSERT INTO recording_credits VALUES ('track-next',0,'artist-search','credited');",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        beat(
            &router,
            &builtin_credential,
            1,
            Some(json!({
                "ffprobe":true,"sources":[]
            }))
        )
        .await,
        StatusCode::OK
    );
    let (status, blocked) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(&builtin_credential),
        None,
        Some(&local),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(blocked["job"].is_null());
    assert_eq!(
        beat(&router, &worker_credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    let (status, allocated) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&worker_credential),
        None,
        Some(&external),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(allocated["job"]["id"], "job-next");
    assert_eq!(allocated["download"]["endpoint"], "https://storage.local/");
}
