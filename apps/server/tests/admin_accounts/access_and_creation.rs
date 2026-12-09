use super::*;

#[tokio::test]
async fn admin_routes_reject_anonymous_callers_and_plain_users() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let (status, created) = create(&router, owner_token, "Гость", "user").await;
    assert_eq!(status, StatusCode::CREATED);
    let guest_id = created["user"]["id"].as_str().unwrap().to_owned();
    let temporary = created["temporary_password"].as_str().unwrap();
    let (_, guest) = login(&router, "Гость", temporary, Uuid::new_v4()).await;
    let guest_token = guest["access_token"].as_str().unwrap();

    let routes: Vec<(Method, String, Option<Value>)> = vec![
        (Method::GET, "/v1/admin/status".into(), None),
        (Method::GET, "/v1/admin/users".into(), None),
        (
            Method::POST,
            "/v1/admin/users".into(),
            Some(json!({ "username": "Кто-то", "role": "user" })),
        ),
        (
            Method::PATCH,
            format!("/v1/admin/users/{guest_id}"),
            Some(json!({ "status": "blocked", "version": 1 })),
        ),
        (
            Method::POST,
            format!("/v1/admin/users/{guest_id}/password-reset"),
            None,
        ),
        (
            Method::GET,
            format!("/v1/admin/users/{guest_id}/devices"),
            None,
        ),
        (
            Method::DELETE,
            format!("/v1/admin/users/{guest_id}/devices/{}", Uuid::new_v4()),
            None,
        ),
    ];
    for (method, path, body) in &routes {
        let key = Uuid::new_v4();
        assert_eq!(
            call_key(
                &router,
                method.clone(),
                path,
                None,
                Some(key),
                body.as_ref()
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
        assert_eq!(
            call_key(
                &router,
                method.clone(),
                path,
                Some(guest_token),
                Some(key),
                body.as_ref()
            )
            .await
            .0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }

    // The account in the forced-rotation status is not an administrator either.
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/admin/status",
            Some(guest_token),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, body) = call(
        &router,
        Method::GET,
        "/v1/admin/status",
        Some(owner_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["database_bytes"].as_i64().unwrap() > 0);
    assert!(body["schema_version"].as_i64().unwrap() >= 29);
    assert!(body["jobs_running"].as_i64().unwrap() >= 0);
    assert!(body["disk_free_bytes"].as_i64().unwrap() > 0);
    assert!(!body["build_version"].as_str().unwrap().is_empty());
    let mut status_keys: Vec<String> = body.as_object().unwrap().keys().cloned().collect();
    status_keys.sort();
    assert_eq!(
        status_keys,
        [
            "build_version",
            "database_bytes",
            "disk_free_bytes",
            "jobs_running",
            "schema_version"
        ]
    );
}

#[tokio::test]
async fn admin_creates_an_account_with_a_single_use_temporary_password() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();

    // The key is mandatory and the body stays strict.
    assert_eq!(
        call(
            &router,
            Method::POST,
            "/v1/admin/users",
            Some(owner_token),
            Some(&json!({ "username": "Гость", "role": "user" }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for body in [
        json!({ "username": "Гость" }),
        json!({ "username": "Гость", "role": "user", "status": "active" }),
        json!({ "username": " Гость", "role": "user" }),
        json!({ "username": "Гость", "role": "owner" }),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::POST,
                "/v1/admin/users",
                Some(owner_token),
                Some(Uuid::new_v4()),
                Some(&body)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "{body}"
        );
    }

    let key = Uuid::new_v4();
    let body = json!({ "username": "Гость", "role": "user" });
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(owner_token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(first["user"]["username"], "Гость");
    assert_eq!(first["user"]["role"], "user");
    assert_eq!(first["user"]["status"], "must_change_password");
    assert_eq!(first["user"]["version"], 1);
    assert!(first["user"].get("password_hash").is_none());
    let temporary = first["temporary_password"].as_str().unwrap();
    assert!(temporary.chars().count() >= 12);
    let guest_id = first["user"]["id"].as_str().unwrap().to_owned();

    // The same key and body replay the stored answer, credential included.
    let (status, replay) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(owner_token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replay, first);

    // The same key with another body is a digest conflict.
    let (status, error) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(owner_token),
        Some(key),
        Some(&json!({ "username": "Гость", "role": "admin" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");

    // A folded username collision keeps the receipt untouched.
    let (status, error) = create(&router, owner_token, "гость", "user").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_USERNAME_TAKEN");
    let users_count: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(users_count, 2);
    let preferences_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM preferences WHERE user_id = ? AND version = 1")
            .bind(&guest_id)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(preferences_count, 1);
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'create_user' AND target_id = ? AND outcome = 'success'",
    )
    .bind(&guest_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audited, 1);

    // The temporary password signs in once and stays bound to the rotation status.
    let (status, session) = login(&router, "Гость", temporary, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::OK);
    let guest_token = session["access_token"].as_str().unwrap();
    assert_eq!(
        call(&router, Method::GET, "/v1/me", Some(guest_token), None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/me/preferences",
            Some(guest_token),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    // After the issuance window the receipt only reports that it happened.
    sqlx::query("UPDATE admin_action_receipts SET created_at = created_at - 61000")
        .execute(&database)
        .await
        .unwrap();
    let (status, error) = call_key(
        &router,
        Method::POST,
        "/v1/admin/users",
        Some(owner_token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_CREDENTIALS_ALREADY_ISSUED");
    assert!(error.get("temporary_password").is_none());
}
