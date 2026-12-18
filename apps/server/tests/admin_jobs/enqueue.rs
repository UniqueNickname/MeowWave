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

#[tokio::test]
async fn administrator_rerun_targets_next_immutable_revision_idempotently() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let listener = create_user(&router, &token, "Повторное создание").await;
    let request = json!({ "kind":"daily_mix", "user_id": listener });
    let (_, job) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&request),
    )
    .await;
    let id = job["id"].as_str().unwrap();
    let slot = job["slot"].as_str().unwrap();
    let compact = Uuid::parse_str(id).unwrap().simple().to_string();
    sqlx::query(
        "INSERT INTO recommendation_runs(id,user_id,kind,slot,state,config_version,published_at)
         VALUES ('original',?,'daily_mix',?,'ready','old',1)",
    )
    .bind(&listener)
    .bind(slot)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("UPDATE jobs SET id=?,status='succeeded',fence=7 WHERE id=?")
        .bind(&compact)
        .bind(id)
        .execute(&database)
        .await
        .unwrap();
    let key = Uuid::new_v4();
    let path = format!("/v1/admin/jobs/{compact}/retry");
    let first = call_key(&router, Method::POST, &path, Some(&token), Some(key), None).await;
    let replay = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/jobs/{id}/retry"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(first.0, StatusCode::ACCEPTED);
    assert_eq!(first, replay);
    assert_eq!(
        sqlx::query_as::<_, (i64, i64)>("SELECT generation_revision, fence FROM jobs WHERE id=?")
            .bind(&compact)
            .fetch_one(&database)
            .await
            .unwrap(),
        (2, 8)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM recommendation_runs WHERE id='original'"
        )
        .fetch_one(&database)
        .await
        .unwrap(),
        1
    );
}

#[tokio::test]
async fn manual_rerun_waits_for_an_active_recommendation_fence() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let listener = create_user(&router, &token, "Приоритет").await;
    let request = json!({"kind":"daily_mix","user_id":listener});
    let (_, job) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&request),
    )
    .await;
    let id = job["id"].as_str().unwrap();
    sqlx::query(
        "UPDATE jobs SET status='running',lease_until=9223372036854775807, fence=7 WHERE id=?",
    )
    .bind(id)
    .execute(&database)
    .await
    .unwrap();
    let path = format!("/v1/admin/jobs/{id}/retry");
    let key = Uuid::new_v4();
    let first = call_key(&router, Method::POST, &path, Some(&token), Some(key), None).await;
    let replay = call_key(&router, Method::POST, &path, Some(&token), Some(key), None).await;
    assert_eq!(first.0, StatusCode::ACCEPTED);
    assert_eq!(first, replay);
    let state: (String, i64, i64, i64) = sqlx::query_as(
        "SELECT status,fence,generation_revision,pending_rerun FROM jobs WHERE id=?",
    )
    .bind(id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(state, ("running".into(), 7, 1, 1));
}
