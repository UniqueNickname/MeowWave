use super::*;

#[tokio::test]
async fn manual_batch_deduplicates_and_can_be_cancelled_without_changing_auto_fill() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    sqlx::query("UPDATE storage_policy SET auto_fill_enabled = 0")
        .execute(&database)
        .await
        .unwrap();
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

#[tokio::test]
async fn clearing_history_keeps_active_jobs_and_durable_intents() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    sqlx::raw_sql(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('track', 'Track', 'track', 'studio', 0, 1);
         INSERT INTO storage_recording_intents VALUES ('track', 0);
         INSERT INTO storage_batches (id, scope, created_at, cancelled_at)
         VALUES ('old', 'all_intents', 0, 1), ('active', 'all_intents', 1, NULL);
         INSERT INTO storage_jobs (id, recording_id, kind, created_at, status, batch_id)
         VALUES ('failed', 'track', 'resolve', 0, 'failed', 'old'),
                ('completed', 'track', 'resolve', 0, 'completed', 'old'),
                ('cancelled', 'track', 'resolve', 0, 'cancelled', 'old');
         UPDATE storage_jobs SET batch_id = 'active' WHERE status = 'queued';",
    )
    .execute(&database)
    .await
    .unwrap();
    let path = "/v1/admin/storage/queue/clear";
    let key = Uuid::new_v4();
    let (status, first) =
        call_key(&router, Method::POST, path, Some(&owner), Some(key), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["changed"], true);
    let (status, replay) =
        call_key(&router, Method::POST, path, Some(&owner), Some(key), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first, replay);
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
    for status in ["failed", "completed", "cancelled"] {
        assert_eq!(queue["counts"][status], 0);
    }
    assert_eq!(queue["items"].as_array().unwrap().len(), 1);
    assert_eq!(queue["batches"].as_array().unwrap().len(), 1);
    assert_eq!(queue["batches"][0]["id"], "active");
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_jobs")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(jobs, 4);
    let intents: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_recording_intents")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(intents, 1);
    let (_, second) = call_key(
        &router,
        Method::POST,
        path,
        Some(&owner),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(second["changed"], false);
}
