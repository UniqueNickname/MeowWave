use super::*;

const PATH: &str = "/v1/admin/recommendation-jobs";

#[tokio::test]
async fn manual_periodic_generation_is_confirmed_atomic_and_uses_the_admin_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, app) = setup(tmp.path()).await;
    let session = login(&app, "Владелец", PASSWORD).await;
    let token = session["access_token"].as_str().unwrap();
    let actor: String = sqlx::query_scalar("SELECT id FROM users WHERE role='admin'")
        .fetch_one(&db)
        .await
        .unwrap();
    let key = Uuid::new_v4();
    let body = json!({"target":"all_periodic","confirm_bulk":true});
    let (status, _) = call_key(
        &app,
        Method::POST,
        PATH,
        Some(token),
        Some(key),
        Some(&json!({"target":"all_periodic"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, first) = call_key(
        &app,
        Method::POST,
        PATH,
        Some(token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let jobs = first["items"].as_array().unwrap();
    assert_eq!(jobs.len(), 6);
    assert!(jobs
        .iter()
        .all(|job| job["scope"] == actor && job["status"] == "queued"));
    let (_, replay) = call_key(
        &app,
        Method::POST,
        PATH,
        Some(token),
        Some(key),
        Some(&body),
    )
    .await;
    assert_eq!(replay, first);
    let (status, duplicate) = call_key(
        &app,
        Method::POST,
        PATH,
        Some(token),
        Some(Uuid::new_v4()),
        Some(&json!({"target":"daily_mix"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(duplicate["items"][0]["id"], first["items"][0]["id"]);
    let total: i64 =
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE scope=? AND manual_priority=1")
            .bind(actor)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(total, 6);
    let (status, _) = call_key(
        &app,
        Method::POST,
        PATH,
        Some(token),
        Some(Uuid::new_v4()),
        Some(&json!({"target":"daily_mix","user_id":Uuid::new_v4()})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn cancelling_a_queued_generation_replays_without_publishing() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, app) = setup(tmp.path()).await;
    let token = owner_token(&app).await;
    let (_, scheduled) = call_key(
        &app,
        Method::POST,
        PATH,
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&json!({"target":"daily_mix"})),
    )
    .await;
    let id = scheduled["items"][0]["id"].as_str().unwrap();
    let path = format!("{PATH}/{id}/cancel");
    let key = Uuid::new_v4();
    let (status, job) = call_key(&app, Method::POST, &path, Some(&token), Some(key), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(job["status"], "cancelled");
    let (_, replay) = call_key(&app, Method::POST, &path, Some(&token), Some(key), None).await;
    assert_eq!(replay, job);
    let (status, requeued) = call_key(
        &app,
        Method::POST,
        &format!("{PATH}/{id}/retry"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(requeued["status"], "queued");

    let runs: i64 = sqlx::query_scalar("SELECT count(*) FROM recommendation_runs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(runs, 0);
}

#[tokio::test]
async fn manual_jobs_deny_plain_users_and_do_not_expose_other_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, app) = setup(tmp.path()).await;
    let token = owner_token(&app).await;
    let outsider = create_user(&app, &token, "Другой").await;
    let outsider_token = login(&app, "Другой", "a replacement synthetic password").await
        ["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, _) = call_key(&app, Method::GET, PATH, Some(&outsider_token), None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call_key(
        &app,
        Method::POST,
        PATH,
        Some(&outsider_token),
        Some(Uuid::new_v4()),
        Some(&json!({"target":"daily_mix"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let foreign = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO jobs(id,kind,scope,slot,status,scheduled_at,next_attempt_at,manual_priority)
        VALUES(?,'daily_mix',?,'2026-12-19','failed',0,0,1)",
    )
    .bind(foreign.to_string())
    .bind(outsider)
    .execute(&db)
    .await
    .unwrap();
    let (status, list) = call_key(&app, Method::GET, PATH, Some(&token), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"], json!([]));
    for action in ["cancel", "retry"] {
        let (status, _) = call_key(
            &app,
            Method::POST,
            &format!("{PATH}/{foreign}/{action}"),
            Some(&token),
            Some(Uuid::new_v4()),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn completed_daily_job_links_only_the_snapshot_published_by_its_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, app) = setup(tmp.path()).await;
    let token = owner_token(&app).await;
    let (_, queued) = call_key(
        &app,
        Method::POST,
        PATH,
        Some(&token),
        Some(Uuid::new_v4()),
        Some(&json!({"target":"daily_mix"})),
    )
    .await;
    let job = &queued["items"][0];
    let revision = job["revision"].as_i64().unwrap();
    let id = job["id"].as_str().unwrap();
    sqlx::query("UPDATE jobs SET status='succeeded',last_started_at=1000,succeeded_at=1200,finished_at=1200 WHERE id=?")
        .bind(id).execute(&db).await.unwrap();
    let old = Uuid::new_v4().to_string();
    let fresh = Uuid::new_v4().to_string();
    let insert = "INSERT INTO recommendation_runs
        (id,user_id,kind,slot,config_version,state,published_at,generation_revision)
        VALUES(?,?,'daily_mix',?,'fixture','ready',?,?)";
    let owner = job["scope"].as_str().unwrap();
    let slot = job["slot"].as_str().unwrap();
    sqlx::query(insert)
        .bind(&old)
        .bind(owner)
        .bind(slot)
        .bind(999)
        .bind(revision)
        .execute(&db)
        .await
        .unwrap();
    let (_, stale) = call_key(&app, Method::GET, PATH, Some(&token), None, None).await;
    assert!(stale["items"][0].get("collection_id").is_none());
    sqlx::query("DELETE FROM recommendation_runs WHERE id=?")
        .bind(&old)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(insert)
        .bind(&fresh)
        .bind(owner)
        .bind(slot)
        .bind(1100)
        .bind(revision)
        .execute(&db)
        .await
        .unwrap();
    let (_, listed) = call_key(&app, Method::GET, PATH, Some(&token), None, None).await;
    assert_eq!(listed["items"][0]["collection_id"], fresh);
}
