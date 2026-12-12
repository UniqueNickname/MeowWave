use super::*;

#[tokio::test]
async fn owner_removal_blocks_reads_and_preserves_catalog_on_ack_replay() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let recording = Uuid::new_v4();
    let digest = "a".repeat(64);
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
    assert_eq!(paired["read_public_key"].as_str().unwrap().len(), 43);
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
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES (?, 'Track', 'track', 'studio', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO audio_assets
         (id, recording_id, sha256, size_bytes, container, codec, duration_ms, verification_state)
         VALUES ('asset', ?, ?, 3, 'm4a', 'aac', 1000, 'verified')",
    )
    .bind(recording.to_string())
    .bind(&digest)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO storage_objects (node_id, object_key, size_bytes, generation, status, verified_at)
         VALUES (?, ?, 3, 1, 'ready', 1)",
    )
    .bind(node.to_string())
    .bind(&digest)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO storage_audio_objects VALUES ('asset', ?, ?)")
        .bind(node.to_string())
        .bind(&digest)
        .execute(&database)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO storage_asset_permissions VALUES ('asset', 'audio', 'synthetic fixture', 1)",
    )
    .execute(&database)
    .await
    .unwrap();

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
    assert_eq!(queue["deletion_candidates"][0]["title"], "Track");
    assert_eq!(queue["deletion_candidates"][0]["media_kind"], "audio");

    let issue = "/v1/storage/read-ticket";
    let request = json!({"recording_id": recording});
    let (status, reply) = call_key(
        &router,
        Method::POST,
        issue,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let proof = json!({
        "generation": 1, "object_key": digest, "ticket": reply["grant"]["ticket"]
    });
    let path = "/v1/admin/storage/objects/delete";
    let key = Uuid::new_v4();
    let mut removal = json!({
        "node_id": node, "object_key": digest, "size_bytes": 3, "references": 1
    });
    let (status, _) = call_key(&router, Method::POST, path, None, Some(key), Some(&removal)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    removal["references"] = json!(2);
    let (status, _) = call_key(
        &router,
        Method::POST,
        path,
        Some(&owner),
        Some(key),
        Some(&removal),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    removal["references"] = json!(1);
    sqlx::query(
        "INSERT INTO storage_jobs (id, recording_id, kind, created_at)
         VALUES ('active', ?, 'resolve', 0)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        path,
        Some(&owner),
        Some(key),
        Some(&removal),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    sqlx::query("UPDATE storage_jobs SET status = 'cancelled' WHERE id = 'active'")
        .execute(&database)
        .await
        .unwrap();
    for _ in 0..2 {
        let (status, body) = call_key(
            &router,
            Method::POST,
            path,
            Some(&owner),
            Some(key),
            Some(&removal),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["changed"], true);
    }
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read/authorize",
        Some(credential),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, reply) = call_key(
        &router,
        Method::POST,
        issue,
        Some(&owner),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(reply["grant"].is_null());
    let path = "/v1/storage/deletions";
    let (status, reply) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&json!({"generation": 1, "completed_id": null})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["removal"]["id"], key.to_string());
    assert_eq!(reply["removal"]["audio"], true);
    for _ in 0..2 {
        let (status, reply) = call_key(
            &router,
            Method::POST,
            path,
            Some(credential),
            None,
            Some(&json!({"generation": 1, "completed_id": key})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(reply["removal"].is_null());
    }
    let status: String = sqlx::query_scalar("SELECT status FROM storage_objects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(status, "missing");
    let links: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_audio_objects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(links, 0);
    let assets: i64 = sqlx::query_scalar("SELECT count(*) FROM audio_assets")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(assets, 1);
    let recordings: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(recordings, 1);
}
