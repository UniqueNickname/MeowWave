use super::*;

// Preview: проверяет файл снимка (digest, quick_check, foreign keys, схему
// против текущей) и свободное место, затем выдаёт план с TTL.
pub(in super::super) async fn create_restore_plan(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<BackupState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(backup_uuid) = path.map_err(|_| AuthFailure::Validation)?;
    let backup_id = backup_uuid.to_string();
    let body = Value::Null;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    let digest = digest_of("restore_plan", &backup_id, &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "restore_plan",
        &backup_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value));
    }

    let backup = load_backup(&mut transaction, &backup_id).await?;
    if backup.state != "ready" {
        return Err(AuthFailure::BackupNotRestorable);
    }
    let database_file: String =
        sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
            .fetch_one(&mut *transaction)
            .await?;
    let filename = backup_filename(&backup_id);
    let file_path = backups_dir(&database_file)
        .map(|dir| dir.join(&filename))
        .filter(|_| backup.sha256.is_some() && backup.size_bytes.is_some())
        .ok_or(AuthFailure::BackupNotRestorable)?;

    let (size, digest_hex) = hash_backup(&file_path)?;
    if digest_hex != backup.sha256.unwrap_or_default() || Some(size) != backup.size_bytes {
        return Err(AuthFailure::BackupNotRestorable);
    }
    let (schema_version, counts) = inspect_backup(&file_path).await?;
    let current_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&mut *transaction)
        .await?;
    // Восстановление не откатывает схему и не оставляет диск без запаса на
    // защитный снимок (ADMIN.md: digest, схема, свободное место, health).
    if schema_version != backup.schema_version || schema_version > current_version {
        return Err(AuthFailure::BackupNotRestorable);
    }
    let free = fs2::available_space(&database_file)
        .map(|free| i64::try_from(free).unwrap_or(i64::MAX))
        .unwrap_or(0);
    if free < size {
        return Err(AuthFailure::BackupNotRestorable);
    }

    let plan_id = Uuid::new_v4().to_string();
    let summary = format!("schema {schema_version}; {}", counts.join("; "));
    let plan: PlanRow = sqlx::query_as(
        "INSERT INTO restore_plans (id, backup_id, created_at, expires_at, schema_version, summary)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         RETURNING id, backup_id, expires_at, schema_version, summary, committed_at, job_id",
    )
    .bind(&plan_id)
    .bind(&backup_id)
    .bind(now)
    .bind(now + PLAN_TTL_MS)
    .bind(schema_version)
    .bind(&summary)
    .fetch_one(&mut *transaction)
    .await?;
    audit(
        &mut transaction,
        &actor,
        "plan_restore",
        "backup",
        &backup_id,
        &request_id,
        now,
    )
    .await?;
    let response = plan_json(plan)?;
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "restore_plan",
        &backup_id,
        &digest,
        &response,
        StatusCode::CREATED,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::CREATED, Some(response)))
}

// Commit: план жив, снимок по-прежнему пригоден — в очередь встаёт задача
// db_restore с slot = id плана. Физическую замену БД выполняет исполнитель.
pub(in super::super) async fn commit_restore(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<BackupState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(plan_uuid) = path.map_err(|_| AuthFailure::Validation)?;
    let plan_id = plan_uuid.to_string();
    let body = Value::Null;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    let digest = digest_of("restore_commit", &plan_id, &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "restore_commit",
        &plan_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value));
    }

    let plan: Option<PlanRow> = sqlx::query_as(
        "SELECT id, backup_id, expires_at, schema_version, summary, committed_at, job_id
         FROM restore_plans WHERE id = ?1",
    )
    .bind(&plan_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let plan = plan.ok_or(AuthFailure::RestorePlanNotFound)?;
    // Уже подтверждённый план остаётся привязан к своей задаче.
    if plan.committed_at.is_some() {
        let response = crate::admin::job_json_by_id(
            &mut transaction,
            &plan.job_id.ok_or(AuthFailure::Unavailable)?,
        )
        .await?
        .ok_or(AuthFailure::Unavailable)?;
        transaction.commit().await?;
        return Ok(respond(StatusCode::ACCEPTED, Some(response)));
    }
    if plan.expires_at <= now {
        return Err(AuthFailure::RestorePlanExpired);
    }
    let backup = load_backup(&mut transaction, &plan.backup_id).await?;
    if backup.state != "ready" {
        return Err(AuthFailure::BackupNotRestorable);
    }

    let job_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         VALUES (?1, ?2, 'global', ?3, 'queued', ?4, ?4)",
    )
    .bind(&job_id)
    .bind(RESTORE_JOB_KIND)
    .bind(&plan_id)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("UPDATE restore_plans SET committed_at = ?1, job_id = ?2 WHERE id = ?3")
        .bind(now)
        .bind(&job_id)
        .bind(&plan_id)
        .execute(&mut *transaction)
        .await?;
    audit(
        &mut transaction,
        &actor,
        "commit_restore",
        "restore_plan",
        &plan_id,
        &request_id,
        now,
    )
    .await?;
    let response = crate::admin::job_json_by_id(&mut transaction, &job_id)
        .await?
        .ok_or(AuthFailure::Unavailable)?;
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "restore_commit",
        &plan_id,
        &digest,
        &response,
        StatusCode::ACCEPTED,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::ACCEPTED, Some(response)))
}
