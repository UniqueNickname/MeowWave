use super::*;

async fn request(app: &Router, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post(path)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .extension(ConnectInfo(LOCAL_PEER.parse::<SocketAddr>().unwrap()))
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 32_768).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn windows_claims_are_exclusive_and_fenced_across_restart() {
    let directory = tempfile::tempdir().unwrap();
    let (db, app) = setup(directory.path()).await;
    seed(&db).await;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let (a, b) = (
        login(&app, "owner", first).await,
        login(&app, "owner", second).await,
    );
    sqlx::query("UPDATE embedding_models SET manifest = json_set(manifest, '$.runtime', 'onnxruntime') WHERE id = ?")
        .bind(MODEL_ID).execute(&db).await.unwrap();
    let claim = json!({
        "recording_id": COMET_DUP, "model_id": MODEL_ID, "model_version": MODEL_VERSION,
        "artifact_digest": MODEL_DIGEST, "file_digest": "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef"
    });
    const CLAIMS: &str = "/v1/me/embedding-analysis/claims";
    assert_eq!(
        request(&app, CLAIMS, &a, claim.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    sqlx::query("INSERT INTO embedding_analysis_trusted_devices SELECT user_id, id FROM devices")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO device_availability
        SELECT user_id, id, ?, 'available', 1, 0 FROM devices",
    )
    .bind(COMET)
    .execute(&db)
    .await
    .unwrap();

    let (left, right) = tokio::join!(
        request(&app, CLAIMS, &a, claim.clone()),
        request(&app, CLAIMS, &b, claim.clone())
    );
    assert_eq!(left.0, StatusCode::OK, "{}", left.1);
    assert_eq!(right.0, StatusCode::OK, "{}", right.1);
    let (winning, losing, grant, busy) = if left.1["state"] == "leased" {
        (&a, &b, left.1, right.1)
    } else {
        (&b, &a, right.1, left.1)
    };
    assert_eq!(busy["state"], "busy");
    assert_eq!(busy["reason"], "leased");
    assert_eq!(grant["recording_id"], COMET);
    let id = grant["id"].as_str().unwrap();
    let renew = format!("{CLAIMS}/{id}/renew");
    assert_eq!(
        request(&app, &renew, winning, json!({"fence": 1})).await.0,
        StatusCode::OK
    );
    sqlx::query("UPDATE jobs SET lease_until = 1 WHERE id = ?")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();

    drop(app);
    db.close().await;
    let db = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let app = auth_router(db.clone(), &directory.path().join("test-signing-key"))
        .await
        .unwrap();
    let (_, lease) = request(&app, CLAIMS, losing, claim.clone()).await;
    assert_eq!(lease["fence"], 2);
    assert_eq!(lease["id"], id);
    let complete = format!("{CLAIMS}/{id}/complete");
    let old = json!({"fence": 1, "vector": [1, 0, 0, 0]});
    assert_eq!(
        request(&app, &complete, winning, old).await.0,
        StatusCode::CONFLICT
    );
    let result = json!({"fence": 2, "vector": [0, 1, 0, 0]});
    for _ in 0..2 {
        let (status, reply) = request(&app, &complete, losing, result.clone()).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert_eq!(reply["state"], "complete");
    }
    let vector: (i64, Vec<u8>) =
        sqlx::query_as("SELECT trust, vector FROM embeddings WHERE recording_id = ?")
            .bind(COMET)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        vector,
        (
            1,
            [0.0_f32, 1.0, 0.0, 0.0]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect()
        )
    );
    assert_eq!(
        request(&app, CLAIMS, winning, claim).await.1["state"],
        "cached"
    );
}

#[tokio::test]
async fn one_trusted_device_can_hold_twenty_distinct_claims_but_not_twenty_one() {
    let directory = tempfile::tempdir().unwrap();
    let (db, app) = setup(directory.path()).await;
    seed(&db).await;
    let device = Uuid::new_v4();
    let token = login(&app, "owner", device).await;
    sqlx::query("UPDATE embedding_models SET manifest=json_set(manifest,'$.runtime','onnxruntime') WHERE id=?")
        .bind(MODEL_ID).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO embedding_analysis_trusted_devices SELECT user_id,id FROM devices")
        .execute(&db)
        .await
        .unwrap();
    for index in 0..21 {
        let recording = Uuid::new_v4();
        sqlx::query("INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision) VALUES (?,'Track','track','unknown',0,1)")
            .bind(recording.to_string()).execute(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO device_availability SELECT user_id,id,?,'available',1,0 FROM devices",
        )
        .bind(recording.to_string())
        .execute(&db)
        .await
        .unwrap();
        let body = json!({
            "recording_id": recording, "model_id": MODEL_ID, "model_version": MODEL_VERSION,
            "artifact_digest": MODEL_DIGEST, "file_digest": MODEL_DIGEST,
        });
        let (status, reply) = request(&app, "/v1/me/embedding-analysis/claims", &token, body).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert_eq!(reply["state"], if index < 20 { "leased" } else { "busy" });
        if index == 20 {
            assert_eq!(reply["reason"], "capacity");
        }
    }
}
