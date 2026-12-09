use super::*;

#[tokio::test]
async fn admin_lists_and_revokes_devices_of_any_account() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let (_, created) = create(&router, owner_token, "Гость", "user").await;
    let guest_id = created["user"]["id"].as_str().unwrap().to_owned();
    let temporary = created["temporary_password"].as_str().unwrap();
    let first_device = Uuid::new_v4();
    let second_device = Uuid::new_v4();
    let first = login(&router, "Гость", temporary, first_device).await.1;
    let second = login(&router, "Гость", temporary, second_device).await.1;

    let path = format!("/v1/admin/users/{guest_id}/devices");
    let (status, page) = call(&router, Method::GET, &path, Some(owner_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], false);
    let (first_id, second_id) = if first_device.to_string() < second_device.to_string() {
        (first_device.to_string(), second_device.to_string())
    } else {
        (second_device.to_string(), first_device.to_string())
    };
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], first_id);
    assert_eq!(items[1]["id"], second_id);
    assert!(items[0]["last_seen_at"].as_str().unwrap().ends_with('Z'));
    assert!(items[0].get("revoked_at").is_none());
    let mut device_keys: Vec<String> = page.as_object().unwrap().keys().cloned().collect();
    device_keys.sort();
    assert_eq!(device_keys, ["has_more", "items"]);

    // A revoked device appears with its timestamp.
    let revoke_path = format!("/v1/admin/users/{guest_id}/devices/{first_device}");
    let key = Uuid::new_v4();
    let (status, _) = call_key(
        &router,
        Method::DELETE,
        &revoke_path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/me",
            Some(first["access_token"].as_str().unwrap()),
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/me",
            Some(second["access_token"].as_str().unwrap()),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, replay) = call_key(
        &router,
        Method::DELETE,
        &revoke_path,
        Some(owner_token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(replay, Value::Null);
    // Revoking the same device under a new key stays a no-op success.
    assert_eq!(
        call_key(
            &router,
            Method::DELETE,
            &revoke_path,
            Some(owner_token),
            Some(Uuid::new_v4()),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (status, page) = call(&router, Method::GET, &path, Some(owner_token), None).await;
    assert_eq!(status, StatusCode::OK);
    let revoked = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|device| device["id"].as_str() == Some(&first_device.to_string()))
        .unwrap();
    let revoked_at = revoked["revoked_at"].as_str().unwrap();
    assert!(!revoked_at.is_empty());

    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'revoke_device' AND target_id = ?",
    )
    .bind(first_device.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(audited, 1);

    // Unknown accounts and unknown devices keep separate 404 codes.
    assert_eq!(
        call(
            &router,
            Method::GET,
            &format!("/v1/admin/users/{}/devices", Uuid::new_v4()),
            Some(owner_token),
            None
        )
        .await
        .1["code"],
        "USER_NOT_FOUND"
    );
    let (status, error) = call_key(
        &router,
        Method::DELETE,
        &format!("/v1/admin/users/{guest_id}/devices/{}", Uuid::new_v4()),
        Some(owner_token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "DEVICE_NOT_FOUND");
}

#[tokio::test]
async fn admin_pages_are_sealed_per_administrator() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    for name in ["alpha", "beta", "gamma"] {
        assert_eq!(
            create(&router, owner_token, name, "user").await.0,
            StatusCode::CREATED
        );
    }

    let (status, page) = call(
        &router,
        Method::GET,
        "/v1/admin/users?limit=2",
        Some(owner_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], true);
    let first_page = page["items"].as_array().unwrap();
    assert_eq!(first_page[0]["username"], "alpha");
    assert_eq!(first_page[1]["username"], "beta");
    assert!(first_page[0].get("password_hash").is_none());
    assert!(first_page[0].get("created_at").is_none());
    let cursor = page["next_cursor"].as_str().unwrap().to_owned();

    let (status, page) = call(
        &router,
        Method::GET,
        &format!("/v1/admin/users?limit=2&cursor={cursor}"),
        Some(owner_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], false);
    let second_page = page["items"].as_array().unwrap();
    assert_eq!(second_page[0]["username"], "gamma");
    assert_eq!(second_page[1]["username"], "Владелец");
    assert!(page.get("next_cursor").is_none());

    // Garbage cursors and foreign cursors both fail validation.
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/v1/admin/users?cursor=not-a-cursor",
            Some(owner_token),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, created) = create(&router, owner_token, "second", "admin").await;
    assert_eq!(status, StatusCode::CREATED);
    let second_token = activate(
        &router,
        "second",
        created["temporary_password"].as_str().unwrap(),
    )
    .await;
    let (status, error) = call(
        &router,
        Method::GET,
        &format!("/v1/admin/users?cursor={cursor}"),
        Some(&second_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    // Out-of-range limits are rejected before any query runs.
    for limit in ["0", "251"] {
        assert_eq!(
            call(
                &router,
                Method::GET,
                &format!("/v1/admin/users?limit={limit}"),
                Some(owner_token),
                None
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
}
