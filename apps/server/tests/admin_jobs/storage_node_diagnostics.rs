use super::*;

#[tokio::test]
async fn node_list_reports_capabilities_capacity_activity_and_errors() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let worker = Uuid::new_v4();
    let builtin = Uuid::new_v4();
    let credential = paired_node(
        &router,
        &owner,
        worker,
        "https://worker.example",
        Some("external"),
        Some("Worker"),
    )
    .await;
    let builtin_credential = paired_node(
        &router,
        &owner,
        builtin,
        "https://storage.example",
        None,
        None,
    )
    .await;
    policy(&database, 2, 3).await;
    let capabilities = json!({
        "platform": "linux",
        "architecture": "aarch64",
        "version": "0.1.0",
        "ffmpeg": true, "ffprobe": false, "ytdlp": true, "flacora": false,
        "sources": ["youtube"]
    });
    let worker_id = worker.to_string();
    let builtin_id = builtin.to_string();
    assert_eq!(
        beat(&router, &credential, 1, Some(capabilities.clone())).await,
        StatusCode::OK
    );
    sqlx::query("UPDATE storage_nodes SET max_concurrent_jobs = 2 WHERE id = ?")
        .bind(&worker_id)
        .execute(&database)
        .await
        .unwrap();
    let (status, heartbeat) = call_key(
        &router,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(&credential),
        None,
        Some(&json!({
            "generation": 1, "disk_total_bytes": 10000, "disk_free_bytes": 9000,
            "capabilities": capabilities
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(heartbeat["max_concurrent_jobs"], 2);
    queue_audio_job(&database, "job", "recording", "youtube").await;
    sqlx::query(
        "UPDATE storage_jobs SET status = 'running', attempt = 2, fence = 2,
         node_id = ?1, lease_generation = 1,
         lease_until = (SELECT last_heartbeat FROM storage_nodes WHERE id = ?1) + 60000
         WHERE id = 'job'",
    )
    .bind(&worker_id)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO storage_job_reports
         (job_id, fence, node_id, generation, error_code, retryable, status, next_attempt_at)
         VALUES ('job', 1, ?, 1, 'NETWORK', 1, 'retry', 1)",
    )
    .bind(&worker_id)
    .execute(&database)
    .await
    .unwrap();

    let list = || {
        call_key(
            &router,
            Method::GET,
            "/v1/admin/storage/nodes",
            Some(&owner),
            None,
            None,
        )
    };
    let (status, nodes) = list().await;
    assert_eq!(status, StatusCode::OK);
    let nodes_by_id = |nodes: &Value, id: &str| {
        nodes["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == id)
            .unwrap()
            .clone()
    };
    let node = nodes_by_id(&nodes, &worker_id);
    assert_eq!(node["capabilities"], capabilities);
    assert_eq!(node["online"], true);
    assert!(node["last_heartbeat"].as_i64().unwrap() > 0);
    assert_eq!(node["active_jobs"], 1);
    assert_eq!(
        node["active_job_details"],
        json!([{"id": "job", "kind": "audio", "title": "recording"}])
    );
    assert_eq!(node["free_slots"], 1);
    // The previous fence failed, but the newer lease is active.
    assert!(node["last_error_code"].is_null());

    let node = nodes_by_id(&nodes, &builtin_id);
    assert_eq!(node["online"], false);
    assert_eq!(node["active_jobs"], 0);
    assert_eq!(node["active_job_details"], json!([]));
    assert_eq!(node["free_slots"], 0);
    assert!(node["last_heartbeat"].is_null());
    assert!(node["last_error_code"].is_null());

    assert_eq!(
        beat(&router, &builtin_credential, 1, None).await,
        StatusCode::OK
    );
    let (_, nodes) = list().await;
    // The global ceiling leaves two slots even though this node has no override.
    assert_eq!(nodes_by_id(&nodes, &builtin_id)["free_slots"], 2);

    sqlx::query("UPDATE storage_jobs SET lease_until = 1 WHERE id = 'job'")
        .execute(&database)
        .await
        .unwrap();
    let (_, nodes) = list().await;
    let node = nodes_by_id(&nodes, &worker_id);
    assert_eq!(node["active_jobs"], 0);
    assert_eq!(node["free_slots"], 2);

    sqlx::query("UPDATE storage_nodes SET last_heartbeat = 1 WHERE id = ?")
        .bind(&worker_id)
        .execute(&database)
        .await
        .unwrap();
    let (_, nodes) = list().await;
    let node = nodes_by_id(&nodes, &worker_id);
    assert_eq!(node["online"], false);
    assert_eq!(node["free_slots"], 0);
    assert_eq!(node["last_heartbeat"], 1);
}
