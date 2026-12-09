use super::*;

async fn deletion_request(
    router: &Router,
    method: Method,
    path: &str,
    token: &str,
    key: Uuid,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    call_key(router, method, path, Some(token), Some(key), body).await
}

async fn validate_plan(router: &Router, path: &str, token: &str, key: Uuid, phrase: &Value) {
    let (status, error) = deletion_request(
        router,
        Method::POST,
        &format!("{path}/delete-validate"),
        token,
        key,
        Some(&json!({"confirmation": phrase, "password": PASSWORD})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{error}");
}

#[tokio::test]
async fn admin_deletes_accounts_with_rollback_and_re_deletion() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (status, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::OK);
    let owner_token = owner["access_token"].as_str().unwrap();
    let owner_id = owner["user"]["id"].as_str().unwrap();
    let (status, created) = create(&router, owner_token, "Гость", "user").await;
    assert_eq!(status, StatusCode::CREATED);
    let guest_id = created["user"]["id"].as_str().unwrap();
    let temporary = created["temporary_password"].as_str().unwrap();
    let device_id = Uuid::new_v4();
    let (status, guest) = login(&router, "Гость", temporary, device_id).await;
    assert_eq!(status, StatusCode::OK);
    let guest_token = guest["access_token"].as_str().unwrap();
    let (status, _) = call(
        &router,
        Method::POST,
        "/v1/auth/password",
        Some(guest_token),
        Some(&json!({"current_password": temporary, "new_password": REPLACEMENT})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Nonempty child tables and a shared recording expose FK ordering bugs.
    let recording_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
        VALUES (?, 'Shared track', 'shared track', 'original', 1, 1)",
    )
    .bind(&recording_id)
    .execute(&database)
    .await
    .unwrap();
    let playlist_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO playlists (id,user_id,title,revision) VALUES (?, ?, 'Guest', 1)")
        .bind(&playlist_id)
        .bind(guest_id)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO playlist_items (id,user_id,playlist_id,recording_id,order_key)
        VALUES (?, ?, ?, ?, 1)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(guest_id)
    .bind(&playlist_id)
    .bind(&recording_id)
    .execute(&database)
    .await
    .unwrap();
    for user in [owner_id, guest_id] {
        sqlx::query(
            "INSERT INTO likes (user_id,entity_id,active,version,changed_at)
            VALUES (?, ?, 1, 1, 1)",
        )
        .bind(user)
        .bind(&recording_id)
        .execute(&database)
        .await
        .unwrap();
    }

    let path = format!("/v1/admin/users/{guest_id}");
    let preview_path = format!("{path}/delete-preview");
    let validate_path = format!("{path}/delete-validate");
    let key = Uuid::new_v4();
    // Authentication and role checks must precede plan access.
    for (method, endpoint, body) in [
        (Method::POST, preview_path.as_str(), None),
        (
            Method::POST,
            validate_path.as_str(),
            Some(json!({"confirmation": format!("DELETE {guest_id}"), "password": PASSWORD})),
        ),
        (Method::DELETE, path.as_str(), None),
    ] {
        for (token, expected) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(guest_token), StatusCode::FORBIDDEN),
        ] {
            let (status, _) = call_key(
                &router,
                method.clone(),
                endpoint,
                token,
                Some(key),
                body.as_ref(),
            )
            .await;
            assert_eq!(status, expected, "{method} {endpoint}");
        }
    }

    // Direct DELETE without preview and validation must not delete anything.
    let (status, error) =
        deletion_request(&router, Method::DELETE, &path, owner_token, key, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "ACCOUNT_DELETE_PLAN_NOT_FOUND");

    let (status, preview) =
        deletion_request(&router, Method::POST, &preview_path, owner_token, key, None).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["user_id"], guest_id);
    assert_eq!(preview["counts"]["playlists"], 1);
    assert_eq!(preview["counts"]["playlist_items"], 1);
    assert_eq!(preview["counts"]["likes"], 1);
    assert_eq!(preview["validated"], false);
    assert_eq!(
        deletion_request(&router, Method::POST, &preview_path, owner_token, key, None)
            .await
            .1,
        preview
    );

    let (status, error) =
        deletion_request(&router, Method::DELETE, &path, owner_token, key, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "ACCOUNT_DELETE_PLAN_NOT_VALIDATED");

    let (status, error) = deletion_request(
        &router,
        Method::POST,
        &validate_path,
        owner_token,
        key,
        Some(&json!({"confirmation": "wrong phrase", "password": PASSWORD})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    let (status, error) = deletion_request(
        &router,
        Method::POST,
        &validate_path,
        owner_token,
        key,
        Some(&json!({"confirmation": preview["confirmation"], "password": "incorrect password"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["code"], "AUTH_INVALID_CREDENTIALS");
    assert_eq!(
        deletion_request(&router, Method::DELETE, &path, owner_token, key, None)
            .await
            .1["code"],
        "ACCOUNT_DELETE_PLAN_NOT_VALIDATED"
    );
    validate_plan(&router, &path, owner_token, key, &preview["confirmation"]).await;

    // Force a failure late in the transaction, after journal insertion and
    // personal data cleanup. Returning 503 must roll ALL those writes back.
    sqlx::query(
        "CREATE TRIGGER test_abort_deletion BEFORE DELETE ON users
         BEGIN SELECT RAISE(ABORT, 'injected deletion failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        deletion_request(&router, Method::DELETE, &path, owner_token, key, None)
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    for table in [
        "users",
        "preferences",
        "playlists",
        "playlist_items",
        "likes",
        "sessions",
        "devices",
    ] {
        let column = if table == "users" { "id" } else { "user_id" };
        let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {table} WHERE {column} = ?"
        )))
        .bind(guest_id)
        .fetch_one(&database)
        .await
        .unwrap();
        assert_eq!(count, 1, "{table} must survive rollback");
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_deletions WHERE user_id = ?")
        .bind(guest_id)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM deleted_account_credentials")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'delete_user'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(count, 0);
    assert_eq!(
        call(&router, Method::GET, "/v1/me", Some(guest_token), None)
            .await
            .0,
        StatusCode::OK
    );
    sqlx::query("DROP TRIGGER test_abort_deletion")
        .execute(&database)
        .await
        .unwrap();

    let (status, error) =
        deletion_request(&router, Method::DELETE, &path, owner_token, key, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{error}");
    for table in [
        "users",
        "preferences",
        "playlists",
        "playlist_items",
        "likes",
        "sessions",
        "devices",
        "taste_like_revisions",
        "admin_action_receipts",
    ] {
        let column = match table {
            "users" => "id",
            "admin_action_receipts" => "actor_id",
            _ => "user_id",
        };
        let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {table} WHERE {column} = ?"
        )))
        .bind(guest_id)
        .fetch_one(&database)
        .await
        .unwrap();
        assert_eq!(count, 0, "{table} must be purged");
    }
    let (status, error) = call(&router, Method::GET, "/v1/me", Some(guest_token), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["code"], "ACCOUNT_DELETED");
    let (status, error) = call(
        &router,
        Method::POST,
        "/v1/auth/refresh",
        None,
        Some(&json!({
            "refresh_token": guest["refresh_token"],
            "device_id": device_id,
            "request_id": Uuid::new_v4(),
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["code"], "ACCOUNT_DELETED");
    assert_eq!(
        deletion_request(&router, Method::DELETE, &path, owner_token, key, None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let (status, error) = deletion_request(
        &router,
        Method::DELETE,
        &path,
        owner_token,
        Uuid::new_v4(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "USER_NOT_FOUND");

    let actor: String = sqlx::query_scalar("SELECT actor_id FROM user_deletions WHERE user_id = ?")
        .bind(guest_id)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(actor, owner_id);
    let audit: (i64, Option<String>) = sqlx::query_as(
        "SELECT count(*), max(actor_id) FROM audit_log WHERE action = 'delete_user' AND target_id = ?",
    )
    .bind(guest_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audit, (1, Some(owner_id.to_owned())));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE actor_id = ?")
        .bind(guest_id)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM likes WHERE user_id = ? AND entity_id = ? AND active = 1",
    )
    .bind(owner_id)
    .bind(&recording_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(count, 1);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings WHERE id = ?")
        .bind(&recording_id)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        call(&router, Method::GET, "/v1/me", Some(owner_token), None)
            .await
            .0,
        StatusCode::OK
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 0);

    let (status, error) = deletion_request(
        &router,
        Method::POST,
        &format!("/v1/admin/users/{owner_id}/delete-preview"),
        owner_token,
        Uuid::new_v4(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "AUTH_LAST_ADMIN_PROTECTED");
}

#[tokio::test]
async fn account_delete_plan_is_scoped_and_expires() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let (_, second) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let second_token = second["access_token"].as_str().unwrap();
    let (_, created) = create(&router, owner_token, "Guest", "user").await;
    let guest_id = created["user"]["id"].as_str().unwrap();
    let path = format!("/v1/admin/users/{guest_id}");
    let key = Uuid::new_v4();
    let (status, preview) = deletion_request(
        &router,
        Method::POST,
        &format!("{path}/delete-preview"),
        owner_token,
        key,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, error) = deletion_request(
        &router,
        Method::POST,
        &format!("{path}/delete-validate"),
        second_token,
        key,
        Some(&json!({"confirmation": preview["confirmation"], "password": PASSWORD})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "ACCOUNT_DELETE_PLAN_NOT_FOUND");

    sqlx::query("UPDATE account_deletion_plans SET expires_at = 0 WHERE request_id = ?")
        .bind(key.to_string())
        .execute(&database)
        .await
        .unwrap();
    let (status, error) = deletion_request(
        &router,
        Method::POST,
        &format!("{path}/delete-validate"),
        owner_token,
        key,
        Some(&json!({"confirmation": preview["confirmation"], "password": PASSWORD})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "ACCOUNT_DELETE_PLAN_EXPIRED");

    let key = Uuid::new_v4();
    let (status, preview) = deletion_request(
        &router,
        Method::POST,
        &format!("{path}/delete-preview"),
        owner_token,
        key,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    validate_plan(&router, &path, owner_token, key, &preview["confirmation"]).await;
    sqlx::query("UPDATE users SET version = version + 1 WHERE id = ?")
        .bind(guest_id)
        .execute(&database)
        .await
        .unwrap();
    let (status, error) =
        deletion_request(&router, Method::DELETE, &path, owner_token, key, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "SYNC_CONFLICT");
}

#[tokio::test]
async fn validation_does_not_survive_new_session_on_same_device() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str().unwrap();
    let (_, guest) = create(&router, token, "Guest", "user").await;
    let path = format!("/v1/admin/users/{}", guest["user"]["id"].as_str().unwrap());
    let key = Uuid::new_v4();
    let (status, preview) = deletion_request(
        &router,
        Method::POST,
        &format!("{path}/delete-preview"),
        token,
        key,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    validate_plan(&router, &path, token, key, &preview["confirmation"]).await;

    let (status, next) = login(&router, "Владелец", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK);
    let token = next["access_token"].as_str().unwrap();
    let (status, error) =
        deletion_request(&router, Method::DELETE, &path, token, key, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "ACCOUNT_DELETE_PLAN_NOT_VALIDATED");
}
