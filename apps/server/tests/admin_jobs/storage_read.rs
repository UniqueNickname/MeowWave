use super::*;

#[tokio::test]
async fn read_ticket_requires_ready_current_node_and_active_session() {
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

    let request = json!({"recording_id": recording});
    let issue = "/v1/storage/read-ticket";
    let (status, _) = call_key(&router, Method::POST, issue, None, None, Some(&request)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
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
    let grant = &reply["grant"];
    assert_eq!(grant["object_key"], digest);
    assert_eq!(grant["mime_type"], "audio/mp4");
    assert_eq!(grant["size_bytes"], 3);
    assert_eq!(grant["duration_ms"], 1000);
    assert!(grant["origin"].is_null());
    assert_eq!(grant["measured_audio"]["codec"], "aac");

    let authorize = "/v1/storage/read/authorize";
    let mut proof = json!({"generation": 1, "object_key": digest, "ticket": grant["ticket"]});
    let (status, _) = call_key(
        &router,
        Method::POST,
        authorize,
        Some(credential),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    proof["object_key"] = json!("b".repeat(64));
    let (status, _) = call_key(
        &router,
        Method::POST,
        authorize,
        Some(credential),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    proof["object_key"] = json!(digest);
    proof["ticket"] = json!(format!("{}x", grant["ticket"].as_str().unwrap()));
    let (status, _) = call_key(
        &router,
        Method::POST,
        authorize,
        Some(credential),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    proof["ticket"] = grant["ticket"].clone();

    sqlx::query("UPDATE storage_nodes SET last_heartbeat = 0")
        .execute(&database)
        .await
        .unwrap();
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
    let (status, _) = call_key(
        &router,
        Method::POST,
        authorize,
        Some(credential),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    sqlx::query("UPDATE storage_nodes SET last_heartbeat = CAST(unixepoch() AS INTEGER) * 1000")
        .execute(&database)
        .await
        .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/auth/logout",
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call_key(
        &router,
        Method::POST,
        authorize,
        Some(credential),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

pub(super) async fn claim_with_fixture_origin(
    router: &Router,
    claim: &str,
    credential: &str,
    input: &Value,
) -> (StatusCode, Value) {
    let origin = json!({
        "provider":"youtube", "external_key":"abcdefghijk", "canonical_url":null,
        "method":"provider_download", "observed_at_ms":123, "confidence":"verified_descriptor"
    })
    .to_string();
    call_with_header(
        router,
        Method::POST,
        claim,
        Some(credential),
        None,
        Some(input),
        Some(("x-meowwave-audio-origin", &origin)),
    )
    .await
}

pub(super) async fn assert_fallback_origin(router: &Router, owner: &str, recording: &str) {
    let (status, reply) = call_key(
        router,
        Method::POST,
        "/v1/storage/read-ticket",
        Some(owner),
        None,
        Some(&json!({"recording_id":recording})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let grant = &reply["grant"];
    assert_eq!(grant["object_key"], "a".repeat(64));
    assert_eq!(grant["origin"]["external_key"], "abcdefghijk");
    assert_eq!(grant["origin"]["confidence"], "client_reported");
    assert_eq!(grant["measured_audio"]["sample_rate"], 44100);
}

pub(super) async fn claim_import_label(
    router: &Router,
    route: &str,
    credential: &str,
    input: &Value,
    label: &str,
) -> (StatusCode, Value) {
    use meowwave_native_music::audio_provenance::{
        declared_origin_header, DECLARED_IMPORT_ORIGIN_HEADER, LOCAL_FILE_HEADER,
    };
    let encoded = declared_origin_header(label).unwrap();
    call_with_headers(
        router,
        Method::POST,
        route,
        Some(credential),
        None,
        Some(input),
        &[
            (LOCAL_FILE_HEADER, "1"),
            (DECLARED_IMPORT_ORIGIN_HEADER, &encoded),
        ],
    )
    .await
}

pub(super) async fn assert_import_label_scoped(
    router: &Router,
    db: &sqlx::SqlitePool,
    owner: &str,
    second_device: &str,
    recording: &str,
    label: &str,
) {
    let requested = json!({"recording_id": recording});
    let issue = "/v1/storage/read-ticket";
    for same_account in [owner, second_device] {
        let (status, response) = call_key(
            router,
            Method::POST,
            issue,
            Some(same_account),
            None,
            Some(&requested),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response["grant"]["object_key"], "a".repeat(64));
        assert_eq!(response["grant"]["declared_import_origin"], label);
        assert_eq!(response["grant"]["local_file"], true);
        assert!(response["grant"]["origin"].is_null());
    }
    create_user(router, owner, "Другойчитатель").await;
    let different = login(router, "Другойчитатель", "a replacement synthetic password").await;
    let (status, response) = call_key(
        router,
        Method::POST,
        issue,
        different["access_token"].as_str(),
        None,
        Some(&requested),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["grant"]["object_key"], "a".repeat(64));
    assert!(response["grant"]["declared_import_origin"].is_null());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM storage_audio_import_labels")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

pub(super) async fn assert_claim_disabled(
    router: &Router,
    database: &sqlx::SqlitePool,
    claim: &str,
    credential: &str,
    input: &Value,
) {
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled=0")
        .execute(database)
        .await
        .unwrap();
    let (status, _) = call_key(
        router,
        Method::POST,
        claim,
        Some(credential),
        None,
        Some(input),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled=1")
        .execute(database)
        .await
        .unwrap();
}
