use super::*;

#[tokio::test]
async fn restore_plan_previews_a_verified_backup_then_commit_queues_job() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;

    let (status, backup) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let backup_id = backup["id"].as_str().unwrap().to_owned();
    finish_backup(&database, directory.path(), &backup_id).await;

    let (status, plan) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{backup_id}/restore-plan"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let plan_id = plan["id"].as_str().unwrap().to_owned();
    assert_eq!(plan["backup_id"], backup_id);
    assert!(plan["expires_at"].as_str().unwrap().ends_with('Z'));
    assert!(plan["schema_version"].as_i64().unwrap() >= 33);
    assert!(plan["summary"].as_str().unwrap().contains("users="));

    let key = Uuid::new_v4();
    let (status, job) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(job["kind"], "db_restore");
    assert_eq!(job["scope"], "global");
    assert_eq!(job["slot"], plan_id);
    assert_eq!(job["status"], "queued");

    // Повтор ключа — тот же ответ; новый ключ по подтверждённому плану
    // возвращает ту же задачу, дубликаты в очередь не попадают.
    let (status, replay) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(job, replay);
    let (status, again) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(job["id"], again["id"]);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE kind = 'db_restore'")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn restore_plan_rejects_missing_corrupt_and_expired_cases() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let token = owner_token(&router).await;

    // Снимка нет — 404.
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{}/restore-plan", Uuid::new_v4()),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "BACKUP_NOT_FOUND");

    // Снимок ещё не ready — восстанавливать нечего.
    let (status, queued) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let queued_id = queued["id"].as_str().unwrap().to_owned();
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{queued_id}/restore-plan"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "BACKUP_NOT_RESTORABLE");

    // Файл не совпадает с digest из строки backups — preview отказывает.
    let (status, backup) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let backup_id = backup["id"].as_str().unwrap().to_owned();
    finish_backup(&database, directory.path(), &backup_id).await;
    std::fs::write(
        directory
            .path()
            .join("backups")
            .join(format!("{backup_id}.sqlite")),
        "corrupt snapshot",
    )
    .unwrap();
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{backup_id}/restore-plan"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "BACKUP_NOT_RESTORABLE");

    // Плана нет — 404; просроченный план — 409.
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{}/commit", Uuid::new_v4()),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "RESTORE_PLAN_NOT_FOUND");

    // План для plan_backup создаётся, но к моменту commit уже просрочен.
    let (status, plan_backup) = call_key(
        &router,
        Method::POST,
        "/v1/admin/backups",
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let plan_backup_id = plan_backup["id"].as_str().unwrap().to_owned();
    finish_backup(&database, directory.path(), &plan_backup_id).await;
    let (status, plan) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/backups/{plan_backup_id}/restore-plan"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let plan_id = plan["id"].as_str().unwrap().to_owned();
    sqlx::query("UPDATE restore_plans SET expires_at = 1 WHERE id = ?1")
        .bind(&plan_id)
        .execute(&database)
        .await
        .unwrap();
    let (status, body) = call_key(
        &router,
        Method::POST,
        &format!("/v1/admin/restore-plans/{plan_id}/commit"),
        Some(&token),
        Some(Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "RESTORE_PLAN_EXPIRED");
}
