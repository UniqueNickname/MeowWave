use super::*;

#[tokio::test]
async fn admin_updates_roles_and_status_with_version_checks() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let owner_id = owner["user"]["id"].as_str().unwrap().to_owned();
    let owner_version = owner["user"]["version"].as_i64().unwrap();

    let unknown = Uuid::new_v4();
    assert_eq!(
        call_key(
            &router,
            Method::PATCH,
            &format!("/v1/admin/users/{unknown}"),
            Some(owner_token),
            Some(Uuid::new_v4()),
            Some(&json!({ "status": "blocked", "version": 1 })),
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let (_, created) = create(&router, owner_token, "Гость", "user").await;
    let guest_id = created["user"]["id"].as_str().unwrap().to_owned();
    let temporary = created["temporary_password"].as_str().unwrap();
    let device_id = Uuid::new_v4();
    let (_, guest) = login(&router, "Гость", temporary, device_id).await;
    let guest_token = guest["access_token"].as_str().unwrap().to_owned();

    // Only the owner's own password change lifts the forced rotation.
    let (status, error) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "status": "active", "version": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    // Stale versions lose against the current row.
    let (status, error) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "status": "blocked", "version": 9 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "SYNC_CONFLICT");

    // Blocking revokes every live session of the account.
    let (status, updated) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "status": "blocked", "version": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["status"], "blocked");
    assert_eq!(updated["version"], 2);
    assert_eq!(
        call(&router, Method::GET, "/v1/me", Some(&guest_token), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&router, "Гость", temporary, device_id).await.0,
        StatusCode::UNAUTHORIZED
    );

    // The last active administrator cannot be demoted or blocked.
    let (status, error) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{owner_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "role": "user", "version": owner_version })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_LAST_ADMIN_PROTECTED");
    assert_eq!(
        call_key(
            &router,
            Method::PATCH,
            &format!("/v1/admin/users/{owner_id}"),
            Some(owner_token),
            Some(Uuid::new_v4()),
            Some(&json!({ "status": "blocked", "version": owner_version })),
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    // A second active administrator releases the protection. Restore the
    // account, promote it, and activate it through its own password change.
    let key = Uuid::new_v4();
    let (status, _) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(key),
        Some(&json!({ "status": "active", "version": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, replay) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(key),
        Some(&json!({ "status": "active", "version": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay["status"], "active");
    assert_eq!(replay["version"], 3);
    let (status, _) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "role": "admin", "version": 3 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let second_token = activate(&router, "Гость", temporary).await;
    let (status, _) = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{owner_id}"),
        Some(&second_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "role": "user", "version": owner_version })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let audited: Vec<(String, String)> = sqlx::query_as(
        "SELECT action, target_id FROM audit_log WHERE action = 'update_user' ORDER BY created_at",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(
        audited,
        vec![
            ("update_user".to_owned(), guest_id.clone()),
            ("update_user".to_owned(), guest_id.clone()),
            ("update_user".to_owned(), guest_id.clone()),
            ("update_user".to_owned(), owner_id),
        ]
    );
}

#[tokio::test]
async fn admin_resets_passwords_and_revokes_every_session() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let (_, created) = create(&router, owner_token, "Гость", "user").await;
    let guest_id = created["user"]["id"].as_str().unwrap().to_owned();
    let first_temp = created["temporary_password"].as_str().unwrap().to_owned();
    let first_device = Uuid::new_v4();
    let first = login(&router, "Гость", &first_temp, first_device).await.1;
    let second = login(&router, "Гость", &first_temp, Uuid::new_v4()).await.1;

    let key = Uuid::new_v4();
    let path = format!("/v1/admin/users/{guest_id}/password-reset");
    let (status, reset) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reset["user"]["status"], "must_change_password");
    assert_eq!(reset["user"]["version"], 2);
    let second_temp = reset["temporary_password"].as_str().unwrap();
    assert_ne!(second_temp, first_temp);

    // Both devices lose their sessions and the old credential at once.
    for token in [
        first["access_token"].as_str(),
        second["access_token"].as_str(),
    ] {
        assert_eq!(
            call(&router, Method::GET, "/v1/me", token, None).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        call(
            &router,
            Method::POST,
            "/v1/auth/refresh",
            None,
            Some(&json!({
                "refresh_token": first["refresh_token"],
                "device_id": first_device,
                "request_id": Uuid::new_v4().to_string(),
            })),
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&router, "Гость", &first_temp, Uuid::new_v4()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&router, "Гость", second_temp, Uuid::new_v4()).await.0,
        StatusCode::OK
    );

    // The same key replays the same credential inside the issuance window.
    let (status, replay) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, reset);
    sqlx::query("UPDATE admin_action_receipts SET created_at = created_at - 61000")
        .execute(&database)
        .await
        .unwrap();
    let (status, error) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_CREDENTIALS_ALREADY_ISSUED");

    // A new explicit key issues a fresh credential for the same account.
    let (status, fresh) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(fresh["temporary_password"], reset["temporary_password"]);

    // A blocked account stays blocked after the reset.
    let _ = call_key(
        &router,
        Method::PATCH,
        &format!("/v1/admin/users/{guest_id}"),
        Some(owner_token),
        Some(Uuid::new_v4()),
        Some(&json!({ "status": "blocked", "version": 3 })),
    )
    .await;
    let (status, after) = call_key(
        &router,
        Method::POST,
        &path,
        Some(owner_token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after["user"]["status"], "blocked");
    let stored: String = sqlx::query_scalar("SELECT status FROM users WHERE id = ?")
        .bind(&guest_id)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(stored, "blocked");
    assert_eq!(
        login_from(
            &router,
            "Гость",
            after["temporary_password"].as_str().unwrap(),
            Uuid::new_v4(),
            "127.0.0.2:1234",
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    let unknown = Uuid::new_v4();
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            &format!("/v1/admin/users/{unknown}/password-reset"),
            Some(owner_token),
            Some(Uuid::new_v4()),
            None,
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'reset_password' AND target_id = ?",
    )
    .bind(&guest_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audited, 3);
}
