use super::*;

#[tokio::test]
async fn backup_routes_reject_anonymous_callers_and_plain_users() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    create_user(&router, &token, "Гость").await;
    let guest = login(&router, "Гость", "a replacement synthetic password").await;
    let guest = guest["access_token"].as_str().unwrap().to_owned();

    let routes: Vec<(Method, String)> = vec![
        (Method::GET, "/v1/admin/backups".into()),
        (Method::POST, "/v1/admin/backups".into()),
        (
            Method::POST,
            format!("/v1/admin/backups/{}/restore-plan", Uuid::new_v4()),
        ),
        (
            Method::POST,
            format!("/v1/admin/restore-plans/{}/commit", Uuid::new_v4()),
        ),
    ];
    for (method, path) in &routes {
        let key = Uuid::new_v4();
        assert_eq!(
            call_key(&router, method.clone(), path, None, Some(key), None)
                .await
                .0,
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
        assert_eq!(
            call_key(&router, method.clone(), path, Some(&guest), Some(key), None)
                .await
                .0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn create_backup_queues_worker_job_and_replays_same_key() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;

    let key = Uuid::new_v4();
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let backup_id = first["id"].as_str().unwrap().to_owned();
    assert_eq!(first["state"], "queued");
    assert!(first["schema_version"].as_i64().unwrap() >= 33);
    assert!(first.get("size_bytes").is_none());
    assert!(first.get("sha256").is_none());
    assert!(first["created_at"].as_str().unwrap().ends_with('Z'));

    // Снимок исполняет очередь jobs: одна задача backup_create на снимок.
    let (job_kind, job_slot): (String, String) =
        sqlx::query_as("SELECT kind, slot FROM jobs WHERE scope = 'global'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(
        (job_kind.as_str(), job_slot.as_str()),
        ("backup_create", backup_id.as_str())
    );

    let (status, replay) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(first, replay);

    // Другой ключ — новое намерение и новый снимок.
    let (status, second) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_ne!(first["id"], second["id"]);

    let (status, page) = call_key(
        &router,
        Method::GET,
        "/v1/admin/backups",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["has_more"], false);
}

#[tokio::test]
async fn list_backups_pages_and_rejects_bad_queries() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    for id in 0..3 {
        sqlx::query(
            "INSERT INTO backups (id, created_at, state, schema_version, filename)
             VALUES (?1, ?2, 'queued', 1, ?3)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(id)
        .bind(format!("{id}.sqlite"))
        .execute(&database)
        .await
        .unwrap();
    }

    let (status, page) = call_key(
        &router,
        Method::GET,
        "/v1/admin/backups?limit=2",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();

    let (status, second) = call_key(
        &router,
        Method::GET,
        &format!("/v1/admin/backups?limit=2&cursor={cursor}"),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    assert_eq!(second["has_more"], false);

    let ids: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["items"].as_array().unwrap())
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        3
    );

    for bad in [
        "/v1/admin/backups?limit=0",
        "/v1/admin/backups?limit=251",
        "/v1/admin/backups?cursor=not-a-cursor",
    ] {
        assert_eq!(
            call_key(&router, Method::GET, bad, Some(&token), None, None)
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
}

#[tokio::test]
async fn privileged_mutations_keep_one_idempotency_namespace_across_routers() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let key = Uuid::new_v4();
    let (status, backup) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    for (method, path, body) in [
        (
            Method::POST,
            "/v1/admin/users",
            json!({"username": "Not created", "role": "user"}),
        ),
        (
            Method::PUT,
            "/v1/admin/storage/policy",
            json!({"auto_fill_enabled": false, "revision": 2, "disk_budget_bytes": 1073741824, "max_concurrent_jobs": 2}),
        ),
    ] {
        let (status, body) =
            call_key(&router, method, path, Some(&token), Some(key), Some(&body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}: {body}");
    }

    let (users, backups, policy): (i64, i64, bool) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users), (SELECT count(*) FROM backups),
         (SELECT auto_fill_enabled FROM storage_policy)",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!((users, backups, policy), (1, 1, true));

    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/admin/backups",
            Some(&token),
            Some(key),
            None,
        )
        .await,
        (StatusCode::ACCEPTED, backup),
    );
}
