use super::*;

#[tokio::test]
async fn job_routes_reject_anonymous_callers_and_plain_users() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let guest_id = create_user(&router, &token, "Гость").await;
    let guest = {
        let (status, created) = call_key(
            &router,
            Method::POST,
            "/v1/admin/users",
            Some(&token),
            Some(Uuid::new_v4()),
            Some(&json!({ "username": "Гостья", "role": "user" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let temporary = created["temporary_password"].as_str().unwrap();
        login(&router, "Гостья", temporary).await["access_token"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    let routes: Vec<(Method, String, Option<Value>)> = vec![
        (Method::GET, "/v1/admin/jobs".into(), None),
        (
            Method::POST,
            "/v1/admin/jobs".into(),
            Some(json!({ "kind": "daily_mix", "user_id": guest_id })),
        ),
        (
            Method::POST,
            format!("/v1/admin/jobs/{}/retry", Uuid::new_v4()),
            None,
        ),
        (Method::GET, "/v1/admin/schedule".into(), None),
        (
            Method::PUT,
            "/v1/admin/schedule".into(),
            Some(json!({
                "timezone": "UTC",
                "daily_local_time": "05:00",
                "backup_local_time": "03:00",
                "version": 1,
            })),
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
                Some(&guest),
                Some(key),
                body.as_ref()
            )
            .await
            .0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn enqueue_coalesces_by_kind_scope_and_slot() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let user_id = create_user(&router, &token, "Слушатель").await;

    let body = json!({ "kind": "daily_mix", "user_id": user_id });
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(first["kind"], "daily_mix");
    assert_eq!(first["scope"], user_id);
    assert_eq!(first["status"], "queued");
    assert_eq!(first["attempt"], 0);
    assert!(first["slot"].as_str().unwrap().len() >= 10);

    // Повтор с другим ключом не создаёт вторую задачу: естественный ключ
    // (kind, scope, slot) схлопывает очередь.
    let (status, second) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(first["id"], second["id"]);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 1);

    // Глобальная агрегация слушания живёт без пользователя.
    let (status, aggregate) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&json!({ "kind": "listening_aggregate" })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(aggregate["scope"], "global");

    // Ручной запуск taste refresh всегда целится в 'current'.
    let (status, taste) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&json!({ "kind": "taste_refresh", "user_id": user_id })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(taste["slot"], "current");
}

#[tokio::test]
async fn enqueue_replay_and_validation() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let user_id = create_user(&router, &token, "Слушатель").await;
    let body = json!({ "kind": "daily_mix", "user_id": user_id });

    let key = Uuid::new_v4();
    let (status, first) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, replay) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(first, replay);

    // Тот же ключ с другим телом — конфликт, а не вторая задача.
    let (status, conflict) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(key),
        Some(&json!({ "kind": "weekly_releases", "user_id": user_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "IDEMPOTENCY_MISMATCH");

    // Валидация: без ключа, без пользователя, с пользователем у агрегата,
    // по несуществующему пользователю и с неизвестным видом.
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            "/v1/admin/jobs",
            Some(&token),
            None,
            Some(&body),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for invalid in [
        json!({ "kind": "daily_mix" }),
        json!({ "kind": "listening_aggregate", "user_id": user_id }),
        json!({ "kind": "daily_mix", "user_id": Uuid::new_v4().to_string() }),
        json!({ "kind": "cosmic_scan", "user_id": user_id }),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::POST,
                "/v1/admin/jobs",
                Some(&token),
                Some(Uuid::new_v4()),
                Some(&invalid),
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "{invalid}"
        );
    }
}
