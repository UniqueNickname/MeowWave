// Физическое восстановление БД (ADMIN.md): подтверждённый план restore_plans
// исполняется при запуске сервера — это и есть окно maintenance: слушатель
// ещё не занят, соединений к базе нет. Порядок: заново проверить файл снимка
// (ADMIN.md требует повторной проверки после рестарта), снять защитный снимок
// текущей базы, заменить файл БД, проверить quick_check/foreign_key_check,
// сменить sync epoch (курсоры синхронизации старых клиентов перестают
// действовать), записать итог восстановления и закрыть задачу db_restore.
// При сбое файлы базы возвращаются на место, задача получает retry с
// RESTORE_APPLY_FAILED. Абсолютные пути в API не участвуют: файл снимка
// выводится политикой сервера из id.

use std::{fs, path::Path, path::PathBuf};

use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::auth::now_ms;
use crate::scheduler::RESTORE_JOB_KIND;

// Аренда стартового восстановления: поллер в это время не запущен, но срок
// нужен, чтобы прерванный процесс не блокировал повторный запуск.
const RESTORE_LEASE_MS: i64 = 10 * 60_000;
const RESTORE_RETRY_DELAY_MS: i64 = 60_000;
pub const RESTORE_APPLY_ERROR: &str = "RESTORE_APPLY_FAILED";

#[derive(sqlx::FromRow)]
struct Candidate {
    job_id: String,
    plan_id: String,
    backup_id: String,
    plan_created_at: i64,
    plan_expires_at: i64,
    schema_version: i64,
    summary: String,
    committed_at: i64,
    attempt: i64,
}

// Каталог снимков рядом с файлом основной БД (то же правило, что у
// планировщика backup_create).
fn backups_dir(database_path: &Path) -> PathBuf {
    database_path
        .parent()
        .unwrap_or(Path::new("."))
        .join("backups")
}

fn snapshot_file(database_path: &Path, backup_id: &str) -> PathBuf {
    backups_dir(database_path).join(format!("{backup_id}.sqlite"))
}

// Запасной путь текущей базы на время замены файла.
fn pre_restore_path(database_path: &Path) -> PathBuf {
    let mut path = database_path.as_os_str().to_os_string();
    path.push(".pre-restore");
    PathBuf::from(path)
}

fn side_path(base: &Path, side: &str) -> PathBuf {
    if side.is_empty() {
        base.to_path_buf()
    } else {
        let mut path = base.as_os_str().to_os_string();
        path.push(side);
        PathBuf::from(path)
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut acc, byte| {
            acc.push_str(&format!("{byte:02x}"));
            acc
        })
}

// Открывает файл только для чтения и проверяет его как исполнитель:
// quick_check, foreign_key_check и версию схемы из самого файла.
async fn inspect_file(path: &Path) -> Result<i64, String> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .read_only(true);
    let mut connection = SqliteConnection::connect_with(&options)
        .await
        .map_err(|e| format!("snapshot cannot be opened: {e}"))?;
    let result = async {
        let checks: Vec<String> = sqlx::query_scalar("PRAGMA quick_check")
            .fetch_all(&mut connection)
            .await
            .map_err(|e| format!("snapshot quick_check failed: {e}"))?;
        let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
            .fetch_one(&mut connection)
            .await
            .map_err(|e| format!("snapshot foreign_key_check failed: {e}"))?;
        if checks.len() != 1 || checks[0] != "ok" || violations != 0 {
            return Err("snapshot integrity check failed".to_string());
        }
        let schema_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
            .fetch_one(&mut connection)
            .await
            .map_err(|e| format!("snapshot schema is unknown: {e}"))?;
        Ok(schema_version)
    }
    .await;
    let _ = connection.close().await;
    result
}

// Сверяет файл снимка со строкой backups: digest, размер, health и версия
// схемы не опережает текущую базу.
async fn verify_snapshot(
    database: &SqlitePool,
    database_path: &Path,
    backup_id: &str,
) -> Result<(), String> {
    let row: Option<(String, Option<i64>, Option<String>)> =
        sqlx::query_as("SELECT state, size_bytes, sha256 FROM backups WHERE id = ?1")
            .bind(backup_id)
            .fetch_optional(database)
            .await
            .map_err(|e| e.to_string())?;
    let (state, size_bytes, sha256) = row.ok_or("backup row is missing")?;
    let (Some(size_bytes), Some(sha256)) = (size_bytes, sha256) else {
        return Err("backup row has no digest".into());
    };
    if state != "ready" {
        return Err(format!("backup state is {state}"));
    }
    let file = snapshot_file(database_path, backup_id);
    let bytes = fs::read(&file).map_err(|e| format!("snapshot file is missing: {e}"))?;
    if i64::try_from(bytes.len()).unwrap_or(i64::MAX) != size_bytes || sha256_hex(&bytes) != sha256
    {
        return Err("snapshot digest does not match the backups row".into());
    }
    let schema_version = inspect_file(&file).await?;
    let current_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(database)
        .await
        .map_err(|e| e.to_string())?;
    if schema_version > current_version {
        return Err("snapshot schema is ahead of this binary".into());
    }
    let free = fs2::available_space(database_path)
        .map(|free| i64::try_from(free).unwrap_or(i64::MAX))
        .unwrap_or(0);
    if free < size_bytes {
        return Err("not enough free space for the swap".into());
    }
    Ok(())
}

// Защитный снимок текущей базы до замены файла: обычная строка backups плюс
// проверенный файл, чтобы при сбое осталось согласие с политикой хранения.
// Итог возвращается: после успешной замены строку защитного снимка нужно
// перенести в восстановленную базу, иначе файл на диске останется без записи.
struct GuardRow {
    id: String,
    schema_version: i64,
    size_bytes: i64,
    sha256: String,
    created_at: i64,
}

async fn guard_snapshot(
    database: &SqlitePool,
    database_path: &Path,
    now: i64,
) -> Result<GuardRow, String> {
    let schema_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(database)
        .await
        .map_err(|e| e.to_string())?;
    let guard_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO backups (id, created_at, state, schema_version, filename)
         VALUES (?1, ?2, 'queued', ?3, ?4)",
    )
    .bind(&guard_id)
    .bind(now)
    .bind(schema_version)
    .bind(format!("{guard_id}.sqlite"))
    .execute(database)
    .await
    .map_err(|e| e.to_string())?;
    let target = snapshot_file(database_path, &guard_id);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let outcome = async {
        sqlx::query("VACUUM INTO ?1")
            .bind(target.to_string_lossy().as_ref())
            .execute(database)
            .await
            .map_err(|e| format!("guard snapshot failed: {e}"))?;
        inspect_file(&target).await?;
        let bytes = fs::read(&target).map_err(|e| e.to_string())?;
        let row = GuardRow {
            id: guard_id.clone(),
            schema_version,
            size_bytes: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            sha256: sha256_hex(&bytes),
            created_at: now,
        };
        sqlx::query(
            "UPDATE backups SET state = 'ready', size_bytes = ?2, sha256 = ?3, completed_at = ?4
             WHERE id = ?1",
        )
        .bind(&guard_id)
        .bind(row.size_bytes)
        .bind(&row.sha256)
        .bind(now)
        .execute(database)
        .await
        .map_err(|e| e.to_string())?;
        Ok(row)
    }
    .await;
    let guard = match outcome {
        Ok(row) => row,
        Err(reason) => {
            let _ = fs::remove_file(&target);
            sqlx::query(
                "UPDATE backups SET state = 'failed', error_code = ?2, completed_at = ?3 WHERE id = ?1",
            )
            .bind(&guard_id)
            .bind(RESTORE_APPLY_ERROR)
            .bind(now)
            .execute(database)
            .await
            .map_err(|e| e.to_string())?;
            return Err(reason);
        }
    };
    Ok(guard)
}

async fn mark_job(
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

async fn audit_restore(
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
async fn record_restore_result(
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

// Переносит файлы текущей базы в .pre-restore, ставит на место снимок и
// возвращает открытое соединение, если база прошла миграцию и проверки.
// При любой неудаче файлы возвращаются на место.
async fn swap_database(database_path: &Path, snapshot: &Path) -> Result<SqlitePool, String> {
    let pre = pre_restore_path(database_path);
    for side in ["", "-wal", "-shm"] {
        let source = side_path(database_path, side);
        if !source.exists() {
            continue;
        }
        fs::rename(&source, side_path(&pre, side))
            .map_err(|e| format!("cannot set aside the current database: {e}"))?;
    }
    if let Err(e) = fs::copy(snapshot, database_path) {
        restore_pre(database_path, &pre);
        return Err(format!("cannot copy the snapshot into place: {e}"));
    }
    let verified = async {
        let pool = crate::open_database(database_path)
            .await
            .map_err(|e| format!("restored database did not open: {e}"))?;
        let checks: Vec<String> = sqlx::query_scalar("PRAGMA quick_check")
            .fetch_all(&pool)
            .await
            .map_err(|e| format!("restored database quick_check failed: {e}"))?;
        let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
            .fetch_one(&pool)
            .await
            .map_err(|e| format!("restored database foreign keys: {e}"))?;
        if checks.len() != 1 || checks[0] != "ok" || violations != 0 {
            pool.close().await;
            return Err("restored database failed the health check".to_string());
        }
        Ok(pool)
    }
    .await;
    match verified {
        Ok(pool) => Ok(pool),
        Err(reason) => {
            for side in ["", "-wal", "-shm"] {
                let _ = fs::remove_file(side_path(database_path, side));
            }
            restore_pre(database_path, &pre);
            Err(reason)
        }
    }
}

fn restore_pre(database_path: &Path, pre: &Path) {
    for side in ["", "-wal", "-shm"] {
        let source = side_path(pre, side);
        if !source.exists() {
            continue;
        }
        if let Err(e) = fs::rename(&source, side_path(database_path, side)) {
            eprintln!("Could not restore the previous database file: {e}");
        }
    }
}

// Возвращает true, если подтверждённое восстановление было и файл БД заменён.
// Ошибку возвращает только когда не удалось открыть саму базу: тогда решение
// о восстановлении не принималось вовсе.
pub async fn apply_pending_restore(database_path: &Path) -> Result<bool, String> {
    let database = crate::open_database(database_path)
        .await
        .map_err(|e| format!("could not open the database for restore: {e}"))?;
    let now = now_ms().ok_or("clock is out of range")?;
    let candidate: Option<Candidate> = sqlx::query_as(
        "SELECT j.id AS job_id, j.slot AS plan_id, p.backup_id,
           p.created_at AS plan_created_at, p.expires_at AS plan_expires_at,
           p.schema_version, p.summary, p.committed_at, j.attempt
         FROM jobs j JOIN restore_plans p ON p.id = j.slot
         WHERE j.kind = ?1 AND j.scope = 'global' AND p.committed_at IS NOT NULL
           AND (j.status IN ('queued', 'retry')
                OR (j.status = 'running' AND j.lease_until <= ?2))
         ORDER BY p.created_at DESC LIMIT 1",
    )
    .bind(RESTORE_JOB_KIND)
    .bind(now)
    .fetch_optional(&database)
    .await
    .map_err(|e| e.to_string())?;
    let Some(candidate) = candidate else {
        database.close().await;
        return Ok(false);
    };

    // План мог ждать рестарта: файл снимка проверяется заново (ADMIN.md).
    if let Err(reason) = verify_snapshot(&database, database_path, &candidate.backup_id).await {
        sqlx::query(
            "UPDATE jobs SET status = 'failed', error_code = ?2, lease_until = NULL
             WHERE id = ?1 AND status IN ('queued', 'retry')",
        )
        .bind(&candidate.job_id)
        .bind(RESTORE_APPLY_ERROR)
        .execute(&database)
        .await
        .map_err(|e| e.to_string())?;
        audit_restore(
            &database,
            &candidate.plan_id,
            &candidate.job_id,
            "failure",
            now,
        )
        .await;
        eprintln!("Rejected the committed restore: {reason}");
        database.close().await;
        return Ok(false);
    }
    // Старые неподтверждённые задачи того же вида закрываются, заявка — с fence.
    sqlx::query(
        "UPDATE jobs SET status = 'superseded', lease_until = NULL
         WHERE kind = ?1 AND scope = 'global' AND id != ?2
           AND (status IN ('queued', 'retry') OR (status = 'running' AND lease_until <= ?3))",
    )
    .bind(RESTORE_JOB_KIND)
    .bind(&candidate.job_id)
    .bind(now)
    .execute(&database)
    .await
    .map_err(|e| e.to_string())?;
    let fence: Option<i64> = sqlx::query_scalar(
        "UPDATE jobs SET status = 'running', fence = fence + 1, attempt = attempt + 1,
           last_started_at = ?2, lease_until = ?3
         WHERE id = ?1 AND (status IN ('queued', 'retry') OR (status = 'running' AND lease_until <= ?2))
         RETURNING fence",
    )
    .bind(&candidate.job_id)
    .bind(now)
    .bind(now + RESTORE_LEASE_MS)
    .fetch_optional(&database)
    .await
    .map_err(|e| e.to_string())?;
    let Some(fence) = fence else {
        database.close().await;
        return Ok(false);
    };

    let guard = match guard_snapshot(&database, database_path, now).await {
        Ok(guard) => guard,
        Err(reason) => {
            mark_job(
                &database,
                &candidate.job_id,
                fence,
                "retry",
                Some(RESTORE_APPLY_ERROR),
                None,
                now + RESTORE_RETRY_DELAY_MS,
            )
            .await?;
            audit_restore(
                &database,
                &candidate.plan_id,
                &candidate.job_id,
                "failure",
                now,
            )
            .await;
            eprintln!("Restore retry scheduled: {reason}");
            database.close().await;
            return Ok(false);
        }
    };

    // Пул закрывается перед заменой файла: это окно maintenance.
    database.close().await;
    let snapshot = snapshot_file(database_path, &candidate.backup_id);
    let reopened = match swap_database(database_path, &snapshot).await {
        Ok(pool) => pool,
        Err(reason) => {
            eprintln!("Restore apply failed, the previous database is back in place: {reason}");
            let database = crate::open_database(database_path)
                .await
                .map_err(|e| format!("could not reopen after a failed restore: {e}"))?;
            let now = now_ms().ok_or("clock is out of range")?;
            mark_job(
                &database,
                &candidate.job_id,
                fence,
                "retry",
                Some(RESTORE_APPLY_ERROR),
                None,
                now + RESTORE_RETRY_DELAY_MS,
            )
            .await?;
            audit_restore(
                &database,
                &candidate.plan_id,
                &candidate.job_id,
                "failure",
                now,
            )
            .await;
            database.close().await;
            return Ok(false);
        }
    };
    let now = now_ms().ok_or("clock is out of range")?;
    // Смена epoch делает курсоры и снимки синхронизации прежних клиентов
    // недействительными (ADMIN.md, docs/SYNC.md); журнал остаётся из
    // восстановленной базы.
    sqlx::query("UPDATE sync_state SET epoch = ?2 WHERE singleton = 1")
        .bind(1)
        .bind(Uuid::new_v4().to_string())
        .execute(&reopened)
        .await
        .map_err(|e| e.to_string())?;
    record_restore_result(&reopened, &candidate, &guard, now).await;
    audit_restore(
        &reopened,
        &candidate.plan_id,
        &candidate.job_id,
        "success",
        now,
    )
    .await;
    for side in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(side_path(&pre_restore_path(database_path), side));
    }
    reopened.close().await;
    Ok(true)
}
