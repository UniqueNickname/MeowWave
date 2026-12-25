use super::*;

#[tokio::test]
async fn node_settings_update_is_validated_replayed_and_conflicts_on_unknown_node() {
    let directory = tempfile::tempdir().unwrap();
    let (_database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    paired_node(&router, &owner, node, "https://storage.example", None, None).await;
    let path = format!("/v1/admin/storage/nodes/{node}");
    let key = Uuid::new_v4();
    let body = json!({"display_name": "Main", "preferred": true, "max_concurrent_jobs": 3});
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            &path,
            Some(&owner),
            Some(key),
            Some(&body)
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (_, nodes) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/nodes",
        Some(&owner),
        None,
        None,
    )
    .await;
    let item = &nodes["items"][0];
    assert_eq!(item["display_name"], "Main");
    assert_eq!(item["preferred"], true);
    assert_eq!(item["max_concurrent_jobs"], 3);
    // The same request replays without side effects; a different body conflicts.
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            &path,
            Some(&owner),
            Some(key),
            Some(&body)
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            &path,
            Some(&owner),
            Some(key),
            Some(&json!({"preferred": false}))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            &format!("/v1/admin/storage/nodes/{}", Uuid::new_v4()),
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&body)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    for invalid in [
        json!({"max_concurrent_jobs": 0}),
        json!({"max_concurrent_jobs": 17}),
        json!({"display_name": ""}),
        json!({"display_name": "a".repeat(65)}),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::PUT,
                &path,
                Some(&owner),
                Some(Uuid::new_v4()),
                Some(&invalid)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn per_node_limit_caps_the_shared_concurrency() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let credential = paired_node(&router, &owner, node, "https://storage.local", None, None).await;
    policy(&database, 2, 2).await;
    sqlx::query("UPDATE storage_nodes SET max_concurrent_jobs = 1 WHERE id = ?")
        .bind(node.to_string())
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(beat(&router, &credential, 1, None).await, StatusCode::OK);
    queue_audio_job(&database, "job-a", "track-a", "youtube").await;
    queue_audio_job(&database, "job-b", "track-b", "youtube").await;
    let input = json!({"generation": 1, "policy_revision": 2, "kind": "audio"});
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(&credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["job"]["id"], "job-a");
    let (status, second) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(&credential),
        None,
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(second["job"].is_null());
}

#[tokio::test]
async fn preferred_worker_with_capacity_blocks_other_nodes() {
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
    policy(&database, 2, 2).await;
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            &format!("/v1/admin/storage/nodes/{worker}"),
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&json!({"preferred": true}))
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        beat(&router, &builtin_credential, 1, None).await,
        StatusCode::OK
    );
    assert_eq!(
        beat(&router, &worker_credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    queue_audio_job(&database, "job-a", "track-a", "youtube").await;
    queue_audio_job(&database, "job-b", "track-b", "youtube").await;
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&worker_credential),
        None,
        Some(&json!({"generation": 1, "policy_revision": 2})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["job"]["id"], "job-a");
    // The preferred worker still has free capacity, so the builtin node waits.
    let (status, second) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(&builtin_credential),
        None,
        Some(&json!({"generation": 1, "policy_revision": 2, "kind": "audio"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(second["job"].is_null());
}

#[tokio::test]
async fn preferred_worker_without_a_compatible_source_does_not_block() {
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
            Some(&json!({"preferred": true}))
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        beat(&router, &builtin_credential, 1, None).await,
        StatusCode::OK
    );
    assert_eq!(
        beat(
            &router,
            &worker_credential,
            1,
            Some(json!({"ytdlp": true, "sources": ["soundcloud"]}))
        )
        .await,
        StatusCode::OK
    );
    queue_audio_job(&database, "job-a", "track-a", "youtube").await;
    // The preferred worker cannot serve youtube, so the builtin node claims it.
    let (status, claimed) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(&builtin_credential),
        None,
        Some(&json!({"generation": 1, "policy_revision": 2, "kind": "audio"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(claimed["job"]["id"], "job-a");
}

#[tokio::test]
async fn preferred_external_worker_claims_resolution_and_audio_but_does_not_block_artwork() {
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
    policy(&database, 2, 3).await;
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            &format!("/v1/admin/storage/nodes/{worker}"),
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&json!({"preferred": true}))
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        beat(&router, &builtin_credential, 1, None).await,
        StatusCode::OK
    );
    assert_eq!(
        beat(&router, &worker_credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    sqlx::raw_sql(
        "INSERT INTO release_groups (id,title,sort_key,type,date_precision,created_at)
         VALUES ('group','Group','group','album','unknown',0);
         INSERT INTO releases (id,group_id,title,date_precision,revision)
         VALUES ('rel','group','Album','unknown',1);
         INSERT INTO storage_jobs (id,release_id,kind,created_at)
         VALUES ('art-a','rel','artwork',0);",
    )
    .execute(&database)
    .await
    .unwrap();
    queue_audio_job(&database, "resolve-a", "track-resolve", "youtube").await;
    sqlx::query("UPDATE storage_jobs SET kind = 'resolve', priority = 60 WHERE id = 'resolve-a'")
        .execute(&database)
        .await
        .unwrap();
    queue_audio_job(&database, "audio-a", "track-audio", "youtube").await;

    let claim = "/v1/storage/jobs/claim";
    for kind in ["artwork", "resolve", "audio"] {
        let input = json!({"generation": 1, "policy_revision": 2, "kind": kind});
        // External workers must use the download claim with its storage ticket.
        let (status, _) = call_key(
            &router,
            Method::POST,
            claim,
            Some(&worker_credential),
            None,
            Some(&input),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, claimed) = call_key(
            &router,
            Method::POST,
            claim,
            Some(&builtin_credential),
            None,
            Some(&input),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        if kind == "artwork" {
            // The preferred external worker cannot reserve artwork.
            assert_eq!(claimed["job"]["id"], "art-a");
        } else {
            // It has slots for both audio acquisition kinds, so Storage waits.
            assert!(claimed["job"].is_null());
        }
    }

    // One ordered claim picks higher-priority resolve work even though its
    // id sorts after the audio job. Both kinds receive storage upload tickets.
    for expected_job in ["resolve-a", "audio-a"] {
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
        assert_eq!(claimed["job"]["id"], expected_job);
        assert_eq!(claimed["download"]["endpoint"], "https://storage.local/");
        assert!(claimed["download"]["ticket"].is_string());
    }
}

#[tokio::test]
async fn preferred_builtin_artwork_only_needs_free_capacity() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let ordinary = Uuid::new_v4();
    let preferred = Uuid::new_v4();
    let ordinary_credential = paired_node(
        &router,
        &owner,
        ordinary,
        "https://ordinary.local",
        None,
        None,
    )
    .await;
    let preferred_credential = paired_node(
        &router,
        &owner,
        preferred,
        "https://preferred.local",
        None,
        None,
    )
    .await;
    policy(&database, 2, 2).await;
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            &format!("/v1/admin/storage/nodes/{preferred}"),
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&json!({"preferred": true, "max_concurrent_jobs": 1}))
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    for credential in [&ordinary_credential, &preferred_credential] {
        assert_eq!(beat(&router, credential, 1, None).await, StatusCode::OK);
    }
    sqlx::raw_sql(
        "INSERT INTO release_groups (id,title,sort_key,type,date_precision,created_at)
         VALUES ('group','Group','group','album','unknown',0);
         INSERT INTO releases (id,group_id,title,date_precision,revision)
         VALUES ('rel-a','group','Album A','unknown',1), ('rel-b','group','Album B','unknown',1);
         INSERT INTO storage_jobs (id,release_id,kind,created_at)
         VALUES ('art-a','rel-a','artwork',0), ('art-b','rel-b','artwork',0);",
    )
    .execute(&database)
    .await
    .unwrap();
    let input = json!({"generation": 1, "policy_revision": 2, "kind": "artwork"});
    for (credential, expected_job) in [
        (&ordinary_credential, None),
        (&preferred_credential, Some("art-a")),
        (&ordinary_credential, Some("art-b")),
    ] {
        let (status, claimed) = call_key(
            &router,
            Method::POST,
            "/v1/storage/jobs/claim",
            Some(credential),
            None,
            Some(&input),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        if let Some(expected_job) = expected_job {
            assert_eq!(claimed["job"]["id"], expected_job);
        } else {
            assert!(claimed["job"].is_null());
        }
    }
}

#[path = "storage_workers/search_dispatch.rs"]
mod search_dispatch;
