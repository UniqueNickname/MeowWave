use super::*;

#[tokio::test]
async fn storage_reconnect_requeues_only_copies_that_cannot_be_served() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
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
    let (_, paired) = call_key(
        &router,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&json!({"node_id": node, "token": pairing["token"]})),
    )
    .await;
    let credential = paired["credential"].as_str().unwrap();
    sqlx::query("UPDATE storage_nodes SET generation=2 WHERE id=?")
        .bind(node.to_string())
        .execute(&database)
        .await
        .unwrap();
    let stale = Uuid::new_v4();
    let ready = Uuid::new_v4();
    let unentitled = Uuid::new_v4();
    for (recording, digest_byte, generation, permission) in [
        (stale, "ab", 1, true),
        (ready, "cd", 2, true),
        (unentitled, "ef", 2, false),
    ] {
        let recording = recording.to_string();
        let digest = digest_byte.repeat(32);
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                     VALUES (?, 'Synthetic recording', 'synthetic recording', 'original', 0, 1)",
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
        sqlx::query("INSERT INTO audio_assets
                       (id,recording_id,sha256,size_bytes,container,codec,duration_ms,verification_state)
                     VALUES (?1,?1,?2,42,'flac','flac',1000,'verified')")
            .bind(&recording)
            .bind(&digest)
            .execute(&database)
            .await
            .unwrap();
        if permission {
            sqlx::query(
                "INSERT INTO storage_asset_permissions VALUES (?,'audio','synthetic rights',1)",
            )
            .bind(&recording)
            .execute(&database)
            .await
            .unwrap();
        }
        sqlx::query("INSERT INTO storage_objects VALUES (?,?,42,?,'ready',1)")
            .bind(node.to_string())
            .bind(&digest)
            .bind(generation)
            .execute(&database)
            .await
            .unwrap();
        sqlx::query("INSERT INTO storage_audio_objects VALUES (?,?,?)")
            .bind(&recording)
            .bind(node.to_string())
            .bind(&digest)
            .execute(&database)
            .await
            .unwrap();
    }
    // The subsequent heartbeat, not the initial INSERT trigger, must restore work.
    sqlx::query("UPDATE storage_jobs SET status = 'completed'")
        .execute(&database)
        .await
        .unwrap();
    let issue = "/v1/storage/read-ticket";
    let ready_input = json!({"recording_id":ready});
    let (_, offline) = call_key(
        &router,
        Method::POST,
        issue,
        Some(&owner),
        None,
        Some(&ready_input),
    )
    .await;
    assert!(offline["grant"].is_null());
    let heartbeat = json!({"generation":2,"disk_total_bytes":10000,"disk_free_bytes":9000});
    for _ in 0..2 {
        let (status, _) = call_key(
            &router,
            Method::POST,
            "/v1/storage/heartbeat",
            Some(credential),
            None,
            Some(&heartbeat),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let active: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM storage_jobs WHERE status='queued' ORDER BY recording_id",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    let mut expected = [stale.to_string(), unentitled.to_string()];
    expected.sort();
    assert_eq!(active, expected);
    for id in [stale, unentitled] {
        let (status, pending) = call_key(
            &router,
            Method::POST,
            issue,
            Some(&owner),
            None,
            Some(&json!({"recording_id":id})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(pending["grant"].is_null());
    }
    let (status, direct) = call_key(
        &router,
        Method::POST,
        issue,
        Some(&owner),
        None,
        Some(&ready_input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(direct["grant"]["endpoint"], "https://storage.example/");
    assert_eq!(direct["grant"]["size_bytes"], 42);
    assert!(direct["grant"]["ticket"].as_str().is_some());
}
