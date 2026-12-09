use super::*;

pub(super) async fn mark_job(
    database: &SqlitePool,
    job_id: &str,
    fence: i64,
    status: &str,
    error_code: Option<&str>,
    succeeded_at: Option<i64>,
    next_attempt_at: i64,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE jobs SET status = ?3, error_code = ?4, succeeded_at = ?5,
           lease_until = NULL, next_attempt_at = ?6
         WHERE id = ?1 AND fence = ?2",
    )
    .bind(job_id)
    .bind(fence)
    .bind(status)
    .bind(error_code)
    .bind(succeeded_at)
    .bind(next_attempt_at)
    .execute(database)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) async fn audit_restore(
    database: &SqlitePool,
    plan_id: &str,
    job_id: &str,
    outcome: &str,
    now: i64,
) {
    let result = sqlx::query(
        "INSERT INTO audit_log (id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
         VALUES (?1, NULL, 'restore_apply', 'restore_plan', ?2, ?3, ?4, ?5)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(plan_id)
    .bind(job_id)
    .bind(outcome)
    .bind(now)
    .execute(database)
    .await;
    if let Err(e) = result {
        eprintln!("Could not audit restore apply: {e}");
    }
}

// Восстановленный файл старше плана: строки плана и задачи из него пришли в
// негодность, поэтому итог записывается заново уже в восстановленную базу,
// иначе подтверждение restore из API «испаряется» после рестарта. Строка
// защитного снимка переносится сюда же: его файл лежит в серверном корне и
// должен остаться описанным в таблице backups.
pub(super) async fn record_restore_result(
    database: &SqlitePool,
    candidate: &Candidate,
    guard: &GuardRow,
    now: i64,
) {
    let result = async {
        sqlx::query(
            "INSERT OR REPLACE INTO backups
               (id, created_at, state, size_bytes, sha256, schema_version, filename,
                error_code, completed_at)
             VALUES (?1, ?2, 'ready', ?3, ?4, ?5, ?6, NULL, ?2)",
        )
        .bind(&guard.id)
        .bind(guard.created_at)
        .bind(guard.size_bytes)
        .bind(&guard.sha256)
        .bind(guard.schema_version)
        .bind(format!("{}.sqlite", guard.id))
        .execute(database)
        .await?;
        sqlx::query(
            "INSERT OR REPLACE INTO restore_plans
               (id, backup_id, created_at, expires_at, schema_version, summary,
                committed_at, job_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(&candidate.plan_id)
        .bind(&candidate.backup_id)
        .bind(candidate.plan_created_at)
        .bind(candidate.plan_expires_at)
        .bind(candidate.schema_version)
        .bind(&candidate.summary)
        .bind(candidate.committed_at)
        .bind(&candidate.job_id)
        .execute(database)
        .await?;
        sqlx::query(
            "INSERT OR REPLACE INTO jobs
               (id, kind, scope, slot, status, scheduled_at, last_started_at, succeeded_at,
                attempt, next_attempt_at, lease_until, fence, error_code)
             VALUES (?1, ?2, 'global', ?3, 'succeeded', ?4, ?5, ?5, ?6, ?5, NULL, 1, NULL)",
        )
        .bind(&candidate.job_id)
        .bind(RESTORE_JOB_KIND)
        .bind(&candidate.plan_id)
        .bind(candidate.plan_created_at)
        .bind(now)
        .bind(candidate.attempt)
        .execute(database)
        .await?;
        Ok::<(), sqlx::Error>(())
    }
    .await;
    if let Err(e) = result {
        eprintln!("Could not record the restore result in the restored database: {e}");
    }
}
