use super::*;

#[tokio::test]
async fn manual_batch_deduplicates_and_can_be_cancelled_without_changing_auto_fill() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    sqlx::raw_sql(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('track', 'Track', 'track', 'studio', 0, 1);
         INSERT INTO storage_recording_intents VALUES ('track', 0);",
    )
    .execute(&database)
    .await
    .unwrap();
    let path = "/v1/admin/storage/batches";
    let input = json!({"scope": "all_intents"});
    let (status, first) = call_key(
        &router,
        Method::POST,
        path,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["active_jobs"], 1);
    let (status, second) = call_key(
        &router,
        Method::POST,
        path,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&input),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first, second);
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
    assert_eq!(queue["counts"]["queued"], 1);
    assert_eq!(queue["batches"].as_array().unwrap().len(), 1);
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/batches/cancel",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"batch_id": first["batch_id"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let enabled: bool = sqlx::query_scalar("SELECT auto_fill_enabled FROM storage_policy")
        .fetch_one(&database)
        .await
        .unwrap();
    assert!(!enabled);
    let status: String = sqlx::query_scalar("SELECT status FROM storage_jobs")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(status, "queued");
    let (_, third) = call_key(
        &router,
        Method::POST,
        path,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&input),
    )
    .await;
    assert_ne!(first["batch_id"], third["batch_id"]);
    assert_eq!(third["active_jobs"], 1);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_jobs")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 1);
}
