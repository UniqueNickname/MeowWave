use super::*;

#[tokio::test]
async fn completion_replay_and_inventory_repair_are_fenced() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let recording = Uuid::new_v4().to_string();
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
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision, duration_ms)
         VALUES (?, 'Fixture', 'fixture', 'studio', 0, 1, 1000)",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO recording_sources VALUES ('source', ?, 'youtube', 'abcdefghijk')")
        .bind(&recording)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO storage_recording_intents VALUES (?, 0)")
        .bind(&recording)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled = 1")
        .execute(&database)
        .await
        .unwrap();
    let (status, claim) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(credential),
        None,
        Some(&json!({"generation": 1, "policy_revision": 2, "kind": "resolve"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lease = json!({
        "generation": 1, "policy_revision": 2,
        "job_id": claim["job"]["id"], "fence": claim["job"]["fence"]
    });
    let (status, description) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/describe",
        Some(credential),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(description["sources"][0]["id"], "source");
    let mut payload = json!({
        "lease": lease, "digest": digest, "size_bytes": 3,
        "provenance": "synthetic test fixture",
        "media": {"kind": "audio", "source_id": "source", "container": "m4a",
                  "codec": "aac", "bitrate": 128000, "sample_rate": 44100,
                  "duration_ms": 1000}
    });
    let path = "/v1/storage/jobs/complete";
    payload["media"]["codec"] = json!("flac");
    let (status, _) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    payload["media"]["codec"] = json!("aac");
    let (status, published) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, replay) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(published, replay);
    let raw: String = sqlx::query_scalar("SELECT provenance FROM audio_assets WHERE sha256=?")
        .bind(&digest)
        .fetch_one(&database)
        .await
        .unwrap();
    let metadata: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(metadata["downloaded_via"], "direct");
    assert_eq!(metadata["origin"]["external_key"], "abcdefghijk");
    assert_eq!(metadata["origin"]["confidence"], "verified_descriptor");

    payload["size_bytes"] = json!(4);
    let (status, _) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let path = "/v1/storage/inventory";
    let (status, page) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&json!({"generation": 1, "after": null, "observations": []})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["objects"][0]["object_key"], digest);
    let observed = page["objects"][0]["verified_at"].as_i64().unwrap();
    let mut report = json!({
        "generation": 1, "after": digest,
        "observations": [{"object_key": digest, "size_bytes": 3,
                          "status": "missing", "observed_at": observed - 1}]
    });
    let (status, _) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&report),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ready: String = sqlx::query_scalar("SELECT status FROM storage_objects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(ready, "ready");
    report["observations"][0]["observed_at"] = json!(observed);
    let (status, _) = call_key(
        &router,
        Method::POST,
        path,
        Some(credential),
        None,
        Some(&report),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let missing: String = sqlx::query_scalar("SELECT status FROM storage_objects")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(missing, "missing");
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM storage_jobs WHERE status = 'queued'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn artwork_publication_requires_its_own_ticket_and_permission() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    let release = Uuid::new_v4();
    let digest = "b".repeat(64);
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
        Some(&json!({"generation": 1, "disk_total_bytes": 10000, "disk_free_bytes": 9000})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query(
        "INSERT INTO release_groups (id, title, sort_key, type, date_precision, created_at)
         VALUES ('group', 'Fixture', 'fixture', 'album', 'unknown', 0)",
    )
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO releases (id, group_id, title, date_precision, revision)
         VALUES (?, 'group', 'Fixture', 'unknown', 1)",
    )
    .bind(release.to_string())
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO storage_release_intents VALUES (?, 0)")
        .bind(release.to_string())
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled = 1")
        .execute(&database)
        .await
        .unwrap();
    let (status, claim) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(credential),
        None,
        Some(&json!({"generation": 1, "policy_revision": 2, "kind": "artwork"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let payload = json!({
        "lease": {"generation": 1, "policy_revision": 2,
                  "job_id": claim["job"]["id"], "fence": claim["job"]["fence"]},
        "digest": digest, "size_bytes": 3, "provenance": "synthetic fixture",
        "media": {"kind": "artwork", "mime_type": "image/png", "width": 1, "height": 1}
    });
    let (status, published) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/complete",
        Some(credential),
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let path = "/v1/storage/artwork-ticket";
    let (status, reply) = call_key(
        &router,
        Method::POST,
        path,
        Some(&owner),
        None,
        Some(&json!({"release_id": release})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["grant"]["mime_type"], "image/png");
    let proof = json!({
        "generation": 1, "object_key": digest, "ticket": reply["grant"]["ticket"]
    });
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/read/authorize",
        Some(credential),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("DELETE FROM storage_asset_permissions WHERE asset_id = ?")
        .bind(published["asset_id"].as_str().unwrap())
        .execute(&database)
        .await
        .unwrap();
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
}
