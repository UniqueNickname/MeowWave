use super::*;

#[tokio::test]
async fn list_filters_pages_and_rejects_bad_queries() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let user_id = create_user(&router, &token, "Слушатель").await;

    for kind in [
        "daily_mix",
        "weekly_releases",
        "thematic",
        "radio_seeds",
        "taste_refresh",
    ] {
        let (status, _) = call_key(
            &router,
            Method::POST,
            "/v1/admin/jobs",
            Some(&token),
            Some(Uuid::new_v4()),
            Some(&json!({ "kind": kind, "user_id": user_id })),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{kind}");
    }
    sqlx::query("UPDATE jobs SET status = 'succeeded', succeeded_at = 5 WHERE kind = 'thematic'")
        .execute(&database)
        .await
        .unwrap();

    let (status, page) = call_key(
        &router,
        Method::GET,
        "/v1/admin/jobs?limit=3",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 3);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();

    let (status, second) = call_key(
        &router,
        Method::GET,
        &format!("/v1/admin/jobs?limit=3&cursor={cursor}"),
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["items"].as_array().unwrap().len(), 2);
    assert_eq!(second["has_more"], false);
    assert!(second.get("next_cursor").is_none());

    let ids: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["items"].as_array().unwrap())
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 5);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        5
    );

    let (status, filtered) = call_key(
        &router,
        Method::GET,
        "/v1/admin/jobs?status=succeeded",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = filtered["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["kind"], "thematic");
    assert_eq!(items[0]["status"], "succeeded");
    assert!(items[0].get("succeeded_at").is_some());
    assert!(items[0].get("last_started_at").is_none());

    for bad in [
        "/v1/admin/jobs?limit=0".to_owned(),
        "/v1/admin/jobs?limit=251".to_owned(),
        "/v1/admin/jobs?status=stalled".to_owned(),
        "/v1/admin/jobs?cursor=not-a-cursor".to_owned(),
    ] {
        assert_eq!(
            call_key(&router, Method::GET, &bad, Some(&token), None, None)
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
}

#[tokio::test]
async fn retry_requeues_jobs_and_reports_missing_ones() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let user_id = create_user(&router, &token, "Слушатель").await;

    let missing = Uuid::new_v4();
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/jobs/{missing}/retry"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "JOB_NOT_FOUND");

    let (status, created) = call_key(
        &router,
        Method::POST,
        "/v1/admin/jobs",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&json!({ "kind": "daily_mix", "user_id": user_id })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let job_id = created["id"].as_str().unwrap().to_owned();
    sqlx::query("UPDATE jobs SET status = 'failed', error_code = 'SNAPSHOT_PUBLISH_FAILED', attempt = 3 WHERE id = ?1")
        .bind(&job_id)
        .execute(&database)
        .await
        .unwrap();

    let key = Uuid::new_v4();
    let (status, retried) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/jobs/{job_id}/retry"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(retried["status"], "queued");
    assert_eq!(retried["attempt"], 0);
    assert!(retried.get("error_code").is_none());

    let (status, replay) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/jobs/{job_id}/retry"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(retried, replay);

    // Ручной rerun поднимает fence: исполнитель старой попытки теряет право
    // финализировать задачу (docs/SCHEDULER.md).
    let (fence, status): (i64, String) =
        sqlx::query_as("SELECT fence, status FROM jobs WHERE id = ?1")
            .bind(&job_id)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!((fence, status.as_str()), (1, "queued"));
}

#[tokio::test]
async fn schedule_round_trip_and_version_conflict() {
    let directory = tempfile::tempdir().unwrap();
    let (_, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;

    let (status, seeded) = call_key(
        &router,
        Method::GET,
        "/v1/admin/schedule",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(seeded["timezone"], "UTC");
    assert_eq!(seeded["daily_local_time"], "05:00");
    assert_eq!(seeded["backup_local_time"], "03:00");
    assert_eq!(seeded["version"], 1);

    let update = json!({
        "timezone": "Europe/Berlin",
        "daily_local_time": "04:30",
        "backup_local_time": "02:15",
        "version": 1,
    });
    let key = Uuid::new_v4();
    let (status, updated) = call_key(
        &router,
        Method::PUT,
        "/v1/admin/schedule",
        Some(&token),
        Some(key),
        Some(&update),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["version"], 2);
    assert_eq!(updated["timezone"], "Europe/Berlin");

    let (status, replay) = call_key(
        &router,
        Method::PUT,
        "/v1/admin/schedule",
        Some(&token),
        Some(key),
        Some(&update),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated, replay);

    // Устаревшая версия — конфликт, админ обязан перечитать конфигурацию.
    let (status, conflict) = call_key(
        &router,
        Method::PUT,
        "/v1/admin/schedule",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&update),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "SYNC_CONFLICT");

    for invalid in [
        json!({ "timezone": "UTC", "daily_local_time": "24:00", "backup_local_time": "03:00", "version": 2 }),
        json!({ "timezone": "Bad Zone", "daily_local_time": "05:00", "backup_local_time": "03:00", "version": 2 }),
        json!({ "timezone": "UTC", "daily_local_time": "5:0", "backup_local_time": "3:00", "version": 2 }),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::PUT,
                "/v1/admin/schedule",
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
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            "/v1/admin/schedule",
            Some(&token),
            None,
            Some(&update),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn admin_can_request_due_force_all_or_one_station_with_ownership_guard() {
    let directory = tempfile::tempdir().unwrap();
    let (db, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;
    let owner = create_user(&router, &token, "Радиослушатель").await;
    let other = create_user(&router, &token, "Другой").await;
    let station = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO radio_stations
        (id,user_id,seed_kind,seed_id,config_version,created_at,updated_at)
        VALUES (?,?,'artist',?,'fixture',0,0)",
    )
    .bind(&station)
    .bind(&owner)
    .bind(Uuid::new_v4().to_string())
    .execute(&db)
    .await
    .unwrap();
    let path = "/v1/admin/jobs";
    for (fields, slot) in [
        (
            json!({"kind":"radio_snapshots","user_id":owner}),
            "due/all".into(),
        ),
        (
            json!({"kind":"radio_snapshots","user_id":owner,"radio_mode":"force_all"}),
            "force/all".into(),
        ),
        (
            json!({"kind":"radio_snapshots","user_id":owner,"station_id":station}),
            format!("single/{station}"),
        ),
    ] {
        let key = Uuid::new_v4();
        let (status, response) = call_key(
            &router,
            Method::POST,
            path,
            Some(&token),
            Some(key),
            Some(&fields),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{response}");
        assert_eq!(response["slot"], slot);
        let replay = call_key(
            &router,
            Method::POST,
            path,
            Some(&token),
            Some(key),
            Some(&fields),
        )
        .await;
        assert_eq!(replay, (StatusCode::ACCEPTED, response));
    }
    let mismatch = json!({"kind":"radio_snapshots","user_id":other,"station_id":station});
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            path,
            Some(&token),
            Some(Uuid::new_v4()),
            Some(&mismatch)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}
