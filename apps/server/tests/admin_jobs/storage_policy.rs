use super::*;

#[tokio::test]
async fn storage_policy_is_owner_only_versioned_and_persistent_without_online_nodes() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let path = "/v1/admin/storage/policy";
    let (status, mut policy) = call_key(&router, Method::GET, path, Some(&token), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(policy["auto_fill_enabled"], true);
    assert_eq!(policy["revision"], 2);
    policy["auto_fill_enabled"] = json!(false);
    let key = Uuid::new_v4();
    let (status, updated) = call_key(
        &router,
        Method::PUT,
        path,
        Some(&token),
        Some(key),
        Some(&policy),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["auto_fill_enabled"], false);
    assert_eq!(updated["revision"], 3);
    let (status, replay) = call_key(
        &router,
        Method::PUT,
        path,
        Some(&token),
        Some(key),
        Some(&policy),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, updated);
    let (status, _) = call_key(
        &router,
        Method::PUT,
        path,
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&policy),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let user = create_user(&router, &token, "Reader").await;
    let reader = login(&router, "Reader", "a replacement synthetic password").await;
    let reader_token = reader["access_token"].as_str().unwrap();
    assert_eq!(
        call_key(&router, Method::GET, path, Some(reader_token), None, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    sqlx::query("UPDATE users SET role = 'admin' WHERE id = ?")
        .bind(user)
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        call_key(&router, Method::GET, path, Some(reader_token), None, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    drop(router);
    database.close().await;
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let stored: (bool, i64) =
        sqlx::query_as("SELECT auto_fill_enabled, revision FROM storage_policy")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(stored, (false, 3));
    let audit_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'update_storage_policy'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(audit_count, 1);
}
