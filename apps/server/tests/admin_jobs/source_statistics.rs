use super::*;

#[tokio::test]
async fn storage_source_statistics_rejects_guest_and_non_owner_and_accepts_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (db, app) = setup(dir.path()).await;
    let path = "/v1/admin/storage/source-statistics";
    let (status, _) = call_key(&app, Method::GET, path, None, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let owner = owner_token(&app).await;
    let promoted = create_user(&app, &owner, "StatisticsViewer").await;
    sqlx::query("UPDATE users SET role='admin' WHERE id=?")
        .bind(promoted)
        .execute(&db)
        .await
        .unwrap();
    let session = login(&app, "StatisticsViewer", "a replacement synthetic password").await;
    let other = session["access_token"].as_str().unwrap();
    let (status, _) = call_key(&app, Method::GET, path, Some(other), None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call_key(&app, Method::GET, path, Some(&owner), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["files"], json!([]));
    assert_eq!(body["operations"], json!({}));
    assert_eq!(body["window_hours"], 24);
}
