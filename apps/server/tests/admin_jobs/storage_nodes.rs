use super::*;

#[tokio::test]
async fn storage_pairing_is_single_use_and_revocation_preserves_inventory() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let (status, pairing) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/pairings",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"node_id": node, "endpoint": "https://storage.example"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let pair = json!({"node_id": node, "token": pairing["token"]});
    let (status, result) = call_key(
        &router,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&pair),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let credential = result["credential"].as_str().unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&pair),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let heartbeat = json!({
        "generation": result["generation"],
        "disk_total_bytes": 100,
        "disk_free_bytes": 75
    });
    let beat = "/v1/storage/heartbeat";
    let (status, checked_policy) = call_key(
        &router,
        Method::POST,
        beat,
        Some(credential),
        None,
        Some(&heartbeat),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let visible = &checked_policy["source_policy"];
    assert_eq!(visible["version"], 1);
    let rules = visible["rules"].as_array().unwrap();
    assert!(rules
        .iter()
        .any(|rule| rule["source"] == "youtube" && rule["operation"] == "download"));
    assert!(rules.iter().all(|rule| rule["operation"] != "playback"));
    assert!(visible.get("credential").is_none());
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            beat,
            Some(&owner),
            None,
            Some(&heartbeat)
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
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
    assert_eq!(nodes["items"][0]["online"], true);
    sqlx::query("UPDATE storage_nodes SET last_heartbeat = 0")
        .execute(&database)
        .await
        .unwrap();
    let (_, nodes) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/nodes",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(nodes["items"][0]["online"], false);
    let forget = format!("/v1/admin/storage/nodes/{node}/forget");
    assert_eq!(
        call_key(
            &router,
            Method::DELETE,
            &forget,
            Some(&owner),
            Some(Uuid::new_v4()),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let path = format!("/v1/admin/storage/nodes/{node}");
    assert_eq!(
        call_key(
            &router,
            Method::DELETE,
            &path,
            Some(&owner),
            Some(Uuid::new_v4()),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            beat,
            Some(credential),
            None,
            Some(&heartbeat)
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let request = Uuid::new_v4();
    for _ in 0..2 {
        assert_eq!(
            call_key(
                &router,
                Method::DELETE,
                &forget,
                Some(&owner),
                Some(request),
                None
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
    }
    let (_, nodes) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/nodes",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(nodes["items"], json!([]));
    let (_, queue) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/queue",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(queue["inventory"], json!([]));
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
    assert_eq!(paired["generation"], 2);
    let (_, nodes) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/nodes",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(nodes["items"][0]["enabled"], true);
}

#[tokio::test]
async fn connecting_storage_recovers_local_library_without_repeating_every_heartbeat() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    sqlx::raw_sql(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('track', 'Track', 'track', 'studio', 0, 1),
                ('healthy', 'Healthy', 'healthy', 'studio', 0, 1),
                ('offline', 'Offline', 'offline', 'studio', 0, 1);
         INSERT INTO storage_recording_intents VALUES ('offline', 0);
         INSERT INTO storage_manual_requests VALUES ('track',0), ('healthy',0);
         INSERT INTO device_availability (user_id, device_id, recording_id, state, version, checked_at)
         SELECT user_id, id, 'track', 'available', 1, 0 FROM devices LIMIT 1;
         INSERT INTO device_availability (user_id, device_id, recording_id, state, version, checked_at)
         SELECT user_id, id, 'healthy', 'available', 1, 0 FROM devices LIMIT 1;
         UPDATE storage_jobs SET status = 'completed';
         INSERT INTO storage_nodes (id, credential_hash, endpoint, generation, enabled, revoked_at)
         VALUES ('old', zeroblob(32), 'https://old.example', 1, 0, 1);
         INSERT INTO storage_nodes (id, credential_hash, endpoint, generation)
         VALUES ('healthy-node', randomblob(32), 'https://healthy.example', 1);
         INSERT INTO audio_assets
         (id, recording_id, sha256, size_bytes, container, codec, duration_ms, verification_state)
         VALUES ('old-asset', 'track', lower(hex(zeroblob(32))), 3, 'm4a', 'aac', 1000, 'verified'),
                ('healthy-asset', 'healthy', lower(hex(zeroblob(32))), 3, 'm4a', 'aac', 1000, 'verified');
         INSERT INTO storage_asset_permissions VALUES ('old-asset','audio','synthetic rights',1),
                ('healthy-asset','audio','synthetic rights',1);
         INSERT INTO storage_objects (node_id, object_key, size_bytes, generation, status, verified_at)
         VALUES ('old', lower(hex(zeroblob(32))), 3, 1, 'ready', 1),
                ('healthy-node', lower(hex(zeroblob(32))), 3, 1, 'ready', 1);
         INSERT INTO storage_audio_objects VALUES
         ('old-asset', 'old', lower(hex(zeroblob(32)))),
         ('healthy-asset', 'healthy-node', lower(hex(zeroblob(32))));",
    )
    .execute(&database)
    .await
    .unwrap();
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
    let heartbeat = json!({
        "generation": 1, "disk_total_bytes": 10000, "disk_free_bytes": 9000
    });
    let beat = "/v1/storage/heartbeat";
    for enabled in [false, true, true] {
        sqlx::query("UPDATE storage_policy SET auto_fill_enabled = ?, revision = ?")
            .bind(enabled)
            .bind(if enabled { 4 } else { 3 })
            .execute(&database)
            .await
            .unwrap();
        let (status, _) = call_key(
            &router,
            Method::POST,
            beat,
            Some(credential),
            None,
            Some(&heartbeat),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let queued: Vec<String> = sqlx::query_scalar(
            "SELECT recording_id FROM storage_jobs WHERE status = 'queued' ORDER BY recording_id",
        )
        .fetch_all(&database)
        .await
        .unwrap();
        if enabled {
            assert_eq!(queued, ["offline", "track"]);
        } else {
            assert!(queued.is_empty());
        }
    }
    // A copy becomes missing after the initial catch-up, without a new pairing.
    sqlx::query("UPDATE storage_jobs SET status = 'completed' WHERE status = 'queued'")
        .execute(&database)
        .await
        .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        beat,
        Some(credential),
        None,
        Some(&heartbeat),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let queued: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM storage_jobs WHERE status = 'queued' ORDER BY recording_id",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(queued, ["offline", "track"]);
    sqlx::query("UPDATE storage_jobs SET status = 'failed' WHERE status = 'queued'")
        .execute(&database)
        .await
        .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        beat,
        Some(credential),
        None,
        Some(&heartbeat),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let queued: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_jobs WHERE status = 'queued'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(queued, 0);
}

#[tokio::test]
async fn downloader_settings_are_copied_at_pairing_and_repairs_reset_capabilities() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let credential = paired_node(
        &router,
        &owner,
        node,
        "https://worker.example",
        Some("external"),
        Some("Worker One"),
    )
    .await;
    assert_eq!(
        beat(&router, &credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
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
    assert_eq!(item["role"], "external");
    assert_eq!(item["display_name"], "Worker One");
    assert_eq!(item["capabilities"]["ytdlp"], true);
    assert_eq!(item["capabilities"]["sources"], json!(["youtube"]));
    // A repair re-pair copies the owner's new settings and clears stale
    // capabilities until the node reports them again.
    let credential = paired_node(
        &router,
        &owner,
        node,
        "https://worker2.example",
        Some("external"),
        Some("Worker Two"),
    )
    .await;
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
    assert_eq!(item["endpoint"], "https://worker2.example/");
    assert_eq!(item["display_name"], "Worker Two");
    assert!(item["capabilities"].is_null());
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/storage/heartbeat",
            Some(&credential),
            None,
            Some(&json!({"generation": 1, "disk_total_bytes": 1, "disk_free_bytes": 1}))
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let database: (String,) = sqlx::query_as("SELECT role FROM storage_nodes WHERE id = ?")
        .bind(node.to_string())
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(database.0, "external");
}

#[tokio::test]
async fn capabilities_are_validated_and_a_silent_heartbeat_clears_them() {
    let directory = tempfile::tempdir().unwrap();
    let (_database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let credential = paired_node(&router, &owner, node, "https://worker.example", None, None).await;
    for invalid in [
        json!({"ffmpeg": "yes"}),
        json!({"ffmpeg": true, "bogus": 1}),
        json!({"sources": "youtube"}),
        json!({"sources": [1]}),
        json!({"platform": 1}),
        json!({"architecture": ""}),
        json!({"version": "x".repeat(65)}),
    ] {
        assert_eq!(
            beat(&router, &credential, 1, Some(invalid)).await,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        beat(&router, &credential, 1, Some(worker_capabilities())).await,
        StatusCode::OK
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
    assert_eq!(nodes["items"][0]["capabilities"], worker_capabilities());
    assert_eq!(beat(&router, &credential, 1, None).await, StatusCode::OK);
    let (_, nodes) = call_key(
        &router,
        Method::GET,
        "/v1/admin/storage/nodes",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert!(nodes["items"][0]["capabilities"].is_null());
}

#[path = "storage_node_settings.rs"]
mod storage_node_settings;

#[path = "storage_node_diagnostics.rs"]
mod storage_node_diagnostics;
