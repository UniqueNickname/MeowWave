use super::*;

async fn claim(router: &Router, credential: &str, input: &Value) -> (StatusCode, Value) {
    call_key(
        router,
        Method::POST,
        "/v1/storage/jobs/claim",
        Some(credential),
        None,
        Some(input),
    )
    .await
}

#[tokio::test]
async fn claim_orders_by_priority_then_live_playback_presence() {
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
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(credential),
        None,
        Some(&json!({
            "generation": 1, "disk_total_bytes": 10000, "disk_free_bytes": 9000
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let revision: i64 = sqlx::query_scalar("SELECT revision FROM storage_policy")
        .fetch_one(&database)
        .await
        .unwrap();
    let [auto_track, manual_track, next_track, upgrade_track] =
        std::array::from_fn(|_| Uuid::new_v4());
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('{auto_track}','Auto','auto','original',0,1),
                ('{manual_track}','Manual','manual','original',0,1),
                ('{next_track}','Next','next','original',0,1),
                ('{upgrade_track}','Upgrade','upgrade','original',0,1);
         INSERT INTO storage_recording_intents VALUES
           ('{auto_track}',0),('{manual_track}',0),('{next_track}',0),('{upgrade_track}',0);
          UPDATE storage_jobs SET priority=60 WHERE recording_id='{manual_track}';
          UPDATE storage_jobs SET priority=20 WHERE recording_id IN ('{auto_track}','{next_track}');
         INSERT INTO audio_assets (id,recording_id,sha256,size_bytes,container,codec,duration_ms,verification_state)
         VALUES ('upgrade-asset','{upgrade_track}',lower(hex(zeroblob(32))),42,'flac','flac',1000,'verified');
         INSERT INTO storage_asset_permissions VALUES ('upgrade-asset','audio','test',1);
         INSERT INTO storage_objects
         SELECT id,lower(hex(zeroblob(32))),42,generation,'ready',1 FROM storage_nodes;
         INSERT INTO storage_audio_objects
         SELECT 'upgrade-asset',id,lower(hex(zeroblob(32))) FROM storage_nodes;"
    )))
    .execute(&database)
    .await
    .unwrap();
    let input = json!({"generation": 1, "policy_revision": revision, "kind": "resolve"});
    let (status, first) = claim(&router, credential, &input).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["job"]["recording_id"], manual_track.to_string());
    let complete = |recording: &str| {
        sqlx::query(
            "UPDATE storage_jobs SET status='completed',node_id=NULL,
             lease_generation=NULL,lease_until=NULL
             WHERE recording_id=?1 AND status IN ('queued','running','retry')",
        )
        .bind(recording)
        .execute(&database)
    };
    complete(&manual_track.to_string()).await.unwrap();
    let session = login(&router, "Владелец", PASSWORD).await;
    let token = session["access_token"].as_str().unwrap();
    // Now playing plus one preload track: both outrank the stored priorities.
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/storage/playback-presence",
        Some(token),
        None,
        Some(&json!({"tracks": [next_track, auto_track]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // The presence boost is temporary: stored acquisition priorities stay.
    let next_priority: i64 =
        sqlx::query_scalar("SELECT priority FROM storage_jobs WHERE recording_id=?1")
            .bind(next_track.to_string())
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(next_priority, 20);
    let (status, second) = claim(&router, credential, &input).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["job"]["recording_id"], next_track.to_string());
    complete(&next_track.to_string()).await.unwrap();
    let (status, upgraded) = call_key(
        &router,
        Method::POST,
        "/v1/sync/push",
        Some(token),
        None,
        Some(
            &json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":1,"kind":"storage_audio",
            "entity_id":upgrade_track,"base_version":0,
            "payload":{"action":"quality_upgrade","digest":"c".repeat(64)}}]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(upgraded["receipts"][0]["status"], "applied");
    let upgrade_priority: i64 = sqlx::query_scalar(
        "SELECT priority FROM storage_jobs WHERE recording_id=?1 AND kind='audio'",
    )
    .bind(upgrade_track.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(upgrade_priority, 10);
    let (status, third) = claim(&router, credential, &input).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(third["job"]["recording_id"], auto_track.to_string());
}
