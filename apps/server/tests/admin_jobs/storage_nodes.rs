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
        StatusCode::OK
    );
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
}
