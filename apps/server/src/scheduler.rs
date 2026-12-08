// Фоновый исполнитель (docs/SCHEDULER.md): poller подбирает из jobs задачи
// daily_mix, weekly_releases и thematic, публикует снимки текущего слота
// ленивой публикацией recommendations и ведёт lease/fence/backoff. Задачи
// устаревших слотов закрываются как superseded; публикация снимков
// радио-заставок появится вместе с их конвейерами. Отдельно поллер пересчитывает
// грязные сутки агрегатов слушания (listening_aggregate) и ставит эту задачу сам,
// когда метки появляются. Ещё отдельно исполнитель выполняет снимки БД (ADMIN.md):
// VACUUM INTO в серверный корень backups/ с проверкой quick_check,
// foreign_key_check и digest. Физическую замену БД (db_restore) выполняет модуль
// restore при запуске сервера — до занимания порта, то есть в окне maintenance;
// поллер эти задачи не берёт.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection, SqlitePool};
use tokio::time::{self, MissedTickBehavior};
use uuid::Uuid;

use crate::auth::now_ms;
use crate::auth::ActiveAccount;
use crate::recommendations::{self, daily_slot, slot_hour_ms, weekly_slot, CollectionKind};

const POLL: Duration = Duration::from_secs(15);
const LEASE_MS: i64 = 90_000;

pub(crate) const BACKUP_JOB_KIND: &str = "backup_create";
pub(crate) const RESTORE_JOB_KIND: &str = "db_restore";
pub(crate) const AGGREGATE_JOB_KIND: &str = "listening_aggregate";
pub(crate) const BACKUP_ERROR: &str = "BACKUP_CREATE_FAILED";
const AGGREGATE_ERROR: &str = "LISTENING_AGGREGATE_FAILED";

// Одна попытка пересчитывает не больше стольких суток: остальные дождутся
// следующего цикла, чтобы пакетная сверка не удерживала очередь.
const AGGREGATE_BATCH: i64 = 200;

// После четвёртой попытки снимок закрывается как failed: админ видит итог
// и создаёт новый, бесконечный backoff для бэкапов не предусмотрен.
const BACKUP_MAX_ATTEMPTS: i64 = 4;

#[derive(sqlx::FromRow)]
struct Claimed {
    id: String,
    kind: String,
    scope: String,
    slot: String,
    fence: i64,
    attempt: i64,
}

pub async fn run_snapshot_jobs(database: SqlitePool) {
    let mut ticks = time::interval(POLL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        if poll(&database).await.is_err() {
            eprintln!("Could not process the snapshot jobs queue");
        }
    }
}

fn clock() -> Result<i64, sqlx::Error> {
    now_ms().ok_or_else(|| sqlx::Error::Protocol("Clock is out of range".into()))
}

async fn poll(database: &SqlitePool) -> Result<(), sqlx::Error> {
    enqueue_aggregate(database, clock()?).await?;
    // Агрегаты пересчитываются до снимков рекомендаций: планировщик обещает
    // сверку «перед дневной генерацией» (docs/SCHEDULER.md).
    for _ in 0..2 {
        let Some(job) = claim_global(database, clock()?, AGGREGATE_JOB_KIND).await? else {
            break;
        };
        if process_aggregate(database, &job).await.is_err() {
            retry(database, &job, clock()?, AGGREGATE_ERROR).await?;
        }
    }
    for _ in 0..4 {
        let Some(job) = claim(database, clock()?).await? else {
            break;
        };
        if process(database, &job).await.is_err() {
            retry(database, &job, clock()?, "SNAPSHOT_PUBLISH_FAILED").await?;
        }
    }
    for _ in 0..2 {
        let Some(job) = claim_global(database, clock()?, BACKUP_JOB_KIND).await? else {
            break;
        };
        if process_backup(database, &job).await.is_err() {
            let now = clock()?;
            if job.attempt >= BACKUP_MAX_ATTEMPTS {
                fail_backup(database, &job, now).await?;
            } else {
                retry(database, &job, now, BACKUP_ERROR).await?;
            }
        }
    }
    Ok(())
}

async fn claim(database: &SqlitePool, now: i64) -> Result<Option<Claimed>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE jobs SET status = 'running', fence = fence + 1, attempt = attempt + 1,
           last_started_at = ?1, lease_until = ?2
         WHERE id = (
           SELECT j.id FROM jobs j JOIN users u ON u.id = j.scope
           WHERE j.kind IN ('daily_mix', 'weekly_releases', 'thematic', 'radio_seeds') AND u.status = 'active'
             AND ((j.status IN ('queued', 'retry') AND j.next_attempt_at <= ?1)
                  OR (j.status = 'running' AND j.lease_until <= ?1))
           ORDER BY j.next_attempt_at, j.id LIMIT 1
         )
         RETURNING id, kind, scope, slot, fence, attempt",
    )
    .bind(now)
    .bind(now + LEASE_MS)
    .fetch_optional(database)
    .await
}

async fn process(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3)",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .fetch_one(&mut *transaction)
    .await?;
    if !owns_lease {
        return transaction.commit().await;
    }

    if job.kind == "radio_seeds" {
        // Семена радио живут дневным слотом, как daily_mix: пропущенный слот
        // не выполняется задним числом (docs/SCHEDULER.md).
        let hour_ms = slot_hour_ms(&mut transaction).await?;
        if daily_slot(now, hour_ms) != job.slot {
            sqlx::query(
                "UPDATE jobs SET status = 'superseded', lease_until = NULL WHERE id = ?1 AND fence = ?2",
            )
            .bind(&job.id)
            .bind(job.fence)
            .execute(&mut *transaction)
            .await?;
            return transaction.commit().await;
        }
        recommendations::refresh_radio_seeds(&mut transaction, &job.scope, now)
            .await
            .map_err(|_| sqlx::Error::Protocol("Radio seeds refresh failed".into()))?;
        sqlx::query(
            "UPDATE jobs SET status = 'succeeded', succeeded_at = ?3, lease_until = NULL,
               error_code = NULL
             WHERE id = ?1 AND fence = ?2 AND status = 'running'",
        )
        .bind(&job.id)
        .bind(job.fence)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        return transaction.commit().await;
    }

    let kind: CollectionKind = job
        .kind
        .parse()
        .map_err(|_| sqlx::Error::Protocol("Unknown snapshot kind".into()))?;
    let hour_ms = slot_hour_ms(&mut transaction).await?;
    let current = match kind {
        CollectionKind::WeeklyReleases => weekly_slot(now, hour_ms),
        _ => daily_slot(now, hour_ms),
    };
    if current != job.slot {
        // Пропущенный слот не публикуется задним числом (docs/SCHEDULER.md).
        sqlx::query(
            "UPDATE jobs SET status = 'superseded', lease_until = NULL WHERE id = ?1 AND fence = ?2",
        )
        .bind(&job.id)
        .bind(job.fence)
        .execute(&mut *transaction)
        .await?;
        return transaction.commit().await;
    }

    let account = ActiveAccount {
        user_id: job.scope.clone(),
        device_id: Uuid::nil().to_string(),
        role: "user".to_owned(),
    };
    recommendations::ensure_runs(&mut transaction, &account, Some(kind), now)
        .await
        .map_err(|_| sqlx::Error::Protocol("Snapshot publish failed".into()))?;
    sqlx::query(
        "UPDATE jobs SET status = 'succeeded', succeeded_at = ?3, lease_until = NULL,
           error_code = NULL
         WHERE id = ?1 AND fence = ?2 AND status = 'running'",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}

async fn retry(
    database: &SqlitePool,
    job: &Claimed,
    now: i64,
    error_code: &str,
) -> Result<(), sqlx::Error> {
    let delay = match job.attempt {
        1 => 60_000,
        2 => 300_000,
        3 => 900_000,
        _ => 3_600_000,
    };
    sqlx::query(
        "UPDATE jobs SET status = 'retry', lease_until = NULL, error_code = ?5,
           next_attempt_at = ?4 + abs(random() % (?6 / 10 + 1))
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .bind(now + delay)
    .bind(error_code)
    .bind(delay)
    .execute(database)
    .await?;
    Ok(())
}

// Агрегаты слушания: поллер сам ставит задачу, когда появились грязные сутки
// (docs/SCHEDULER.md). Слот — дневной, как у ручной постановки из admin API,
// поэтому администратор и поллер работают с одной строкой задачи. Живую задачу
// постановка не переоткрывает, чтобы не сбрасывать attempt и аренду.
async fn enqueue_aggregate(database: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
    let dirty: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM listening_dirty_days)")
        .fetch_one(database)
        .await?;
    if !dirty {
        return Ok(());
    }
    let slot = {
        let mut connection = database.acquire().await?;
        daily_slot(now, slot_hour_ms(&mut connection).await?)
    };
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         VALUES (?1, ?2, 'global', ?3, 'queued', ?4, ?4)
         ON CONFLICT (kind, scope, slot) DO UPDATE SET
           status = 'queued', scheduled_at = excluded.scheduled_at,
           next_attempt_at = excluded.next_attempt_at, attempt = 0,
           error_code = NULL, lease_until = NULL
         WHERE jobs.status IN ('succeeded', 'failed', 'superseded')",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(AGGREGATE_JOB_KIND)
    .bind(&slot)
    .bind(now)
    .execute(database)
    .await?;
    Ok(())
}

async fn claim_global(
    database: &SqlitePool,
    now: i64,
    kind: &str,
) -> Result<Option<Claimed>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE jobs SET status = 'running', fence = fence + 1, attempt = attempt + 1,
           last_started_at = ?1, lease_until = ?2
         WHERE id = (
           SELECT j.id FROM jobs j
           WHERE j.kind = ?3
             AND ((j.status IN ('queued', 'retry') AND j.next_attempt_at <= ?1)
                  OR (j.status = 'running' AND j.lease_until <= ?1))
           ORDER BY j.next_attempt_at, j.id LIMIT 1
         )
         RETURNING id, kind, scope, slot, fence, attempt",
    )
    .bind(now)
    .bind(now + LEASE_MS)
    .bind(kind)
    .fetch_optional(database)
    .await
}

// Путь снимка в серверном корне: каталог backups рядом с файлом основной БД,
// имя выводится из id снимка (ADMIN.md: путь выводится политикой сервера).
async fn backup_file(
    connection: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    backup_id: &str,
) -> Result<PathBuf, sqlx::Error> {
    let database_file: String =
        sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
            .fetch_one(&mut **connection)
            .await?;
    Ok(Path::new(&database_file)
        .parent()
        .unwrap_or(Path::new("."))
        .join("backups")
        .join(format!("{backup_id}.sqlite")))
}

// Снимок БД: VACUUM INTO в файл снимка, проверка quick_check/foreign_key_check
// внутри файла и digest для будущего preview. Итог пишется под защитой fence.
async fn process_backup(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3)",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .fetch_one(&mut *transaction)
    .await?;
    if !owns_lease {
        return transaction.commit().await;
    }
    let queued: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM backups WHERE id = ?1 AND state = 'queued')",
    )
    .bind(&job.slot)
    .fetch_one(&mut *transaction)
    .await?;
    if !queued {
        return transaction.commit().await;
    }
    let target = backup_file(&mut transaction, &job.slot).await?;

    // Файл может остаться от прерванной попытки — VACUUM INTO не перезаписывает.
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    }
    let _ = fs::remove_file(&target);
    let target_text = target.to_string_lossy().to_string();
    transaction.commit().await?;

    sqlx::query("VACUUM INTO ?")
        .bind(&target_text)
        .execute(database)
        .await?;

    // Проверка выполняется уже в файле снимка, отдельным соединением.
    let options = SqliteConnectOptions::new()
        .filename(&target)
        .create_if_missing(false)
        .read_only(true);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    let checks: Vec<String> = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_all(&mut connection)
        .await?;
    let foreign_violations: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
            .fetch_one(&mut connection)
            .await?;
    connection.close().await?;
    if checks.len() != 1 || checks[0] != "ok" || foreign_violations != 0 {
        let _ = fs::remove_file(&target);
        return Err(sqlx::Error::Protocol(
            "Backup integrity check failed".into(),
        ));
    }

    let bytes = fs::read(&target).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    let digest = Sha256::digest(&bytes);
    let sha256 = digest.iter().fold(String::new(), |mut acc, byte| {
        acc.push_str(&format!("{byte:02x}"));
        acc
    });
    let size_bytes = i64::try_from(bytes.len()).unwrap_or(i64::MAX);

    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3)",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .fetch_one(&mut *transaction)
    .await?;
    if owns_lease {
        sqlx::query(
            "UPDATE backups SET state = 'ready', size_bytes = ?2, sha256 = ?3, completed_at = ?4
             WHERE id = ?1 AND state = 'queued'",
        )
        .bind(&job.slot)
        .bind(size_bytes)
        .bind(&sha256)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "UPDATE jobs SET status = 'succeeded', succeeded_at = ?3, lease_until = NULL,
               error_code = NULL
             WHERE id = ?1 AND fence = ?2 AND status = 'running'",
        )
        .bind(&job.id)
        .bind(job.fence)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await
}

// Исчерпанные попытки снимка: задача и строка backups закрываются вместе.
async fn fail_backup(database: &SqlitePool, job: &Claimed, now: i64) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE jobs SET status = 'failed', error_code = 'BACKUP_CREATE_FAILED', lease_until = NULL
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    // Обновление привязано к задаче, чтобы не пометить failed чужой снимок.
    sqlx::query(
        "UPDATE backups SET state = 'failed', error_code = 'BACKUP_CREATE_FAILED', completed_at = ?3
         WHERE id = ?1 AND state = 'queued'
           AND EXISTS (SELECT 1 FROM jobs WHERE id = ?2 AND status = 'failed')",
    )
    .bind(&job.slot)
    .bind(&job.id)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}

// Пакетная сверка агрегатов слушания (docs/SCHEDULER.md): грязные сутки
// пересчитываются заново из источников — прослушанное время берётся из
// listening_intervals с обрезкой по границе суток UTC, счётчики попыток — из
// playback_attempts по дню старта попытки. Строка дня удаляется до вставки,
// поэтому испорченное инкрементальной правкой значение не переживает пересчёт,
// а нулевые строки не накапливаются.
async fn process_aggregate(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3)",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .fetch_one(&mut *transaction)
    .await?;
    if !owns_lease {
        return transaction.commit().await;
    }
    let marks: Vec<(String, String)> = sqlx::query_as(
        "SELECT user_id, day FROM listening_dirty_days ORDER BY day, user_id LIMIT ?1",
    )
    .bind(AGGREGATE_BATCH)
    .fetch_all(&mut *transaction)
    .await?;
    for (user_id, day) in marks {
        recompute_day(&mut transaction, &user_id, &day).await?;
        sqlx::query("DELETE FROM listening_dirty_days WHERE user_id = ?1 AND day = ?2")
            .bind(&user_id)
            .bind(&day)
            .execute(&mut *transaction)
            .await?;
    }
    sqlx::query(
        "UPDATE jobs SET status = 'succeeded', succeeded_at = ?3, lease_until = NULL,
           error_code = NULL
         WHERE id = ?1 AND fence = ?2 AND status = 'running'",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}

// Пересчёт одних суток для одного аккаунта. Метка снимается и для повреждённой
// метки даты: источник истины — интервалы и попытки, а не строка прослушанного дня.
async fn recompute_day(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    user_id: &str,
    day: &str,
) -> Result<(), sqlx::Error> {
    let bounds: Option<(Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT CAST(strftime('%s', ?1) AS INTEGER) * 1000,
                CAST(strftime('%s', ?1) AS INTEGER) * 1000 + 86400000",
    )
    .bind(day)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some((Some(day_start), Some(day_end))) = bounds else {
        return Ok(());
    };
    sqlx::query(
        "DELETE FROM listening_daily WHERE user_id = ?1 AND day = ?2 AND dimension = 'recording'",
    )
    .bind(user_id)
    .bind(day)
    .execute(&mut **transaction)
    .await?;
    sqlx::query(
        "WITH played AS (
           SELECT i.recording_id AS bucket,
                  sum(max(0, min(i.ended_at, ?4) - max(i.started_at, ?3))) AS listened_ms
             FROM listening_intervals i
            WHERE i.user_id = ?1 AND i.ended_at > ?3 AND i.started_at < ?4
            GROUP BY i.recording_id
         ),
         attempts AS (
           SELECT a.recording_id AS bucket, sum(a.qualified) AS qualified,
                  sum(a.quick_skip) AS skips, sum(a.full) AS full,
                  sum(a.replay_of IS NOT NULL) AS repeats
             FROM playback_attempts a
            WHERE a.user_id = ?1 AND a.started_at >= ?3 AND a.started_at < ?4
            GROUP BY a.recording_id
         )
         INSERT INTO listening_daily
           (user_id, day, dimension, bucket, listened_ms, qualified, skips, full, repeats)
         SELECT ?1, ?2, 'recording', bucket,
                sum(listened_ms), sum(qualified), sum(skips), sum(full), sum(repeats)
           FROM (
             SELECT bucket, listened_ms, 0 AS qualified, 0 AS skips, 0 AS full, 0 AS repeats
               FROM played
             UNION ALL
             SELECT bucket, 0, qualified, skips, full, repeats FROM attempts
           )
          GROUP BY bucket
         HAVING sum(listened_ms) + sum(qualified) + sum(skips) + sum(full) + sum(repeats) > 0",
    )
    .bind(user_id)
    .bind(day)
    .bind(day_start)
    .bind(day_end)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn add_user(database: &SqlitePool, id: &str) {
        sqlx::query("INSERT INTO users VALUES (?1, ?1, ?1, 'hash', 'user', 'active', 1, 0, 0)")
            .bind(id)
            .execute(database)
            .await
            .unwrap();
    }

    async fn add_job(database: &SqlitePool, kind: &str, scope: &str, slot: &str) {
        sqlx::query(
            "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
             VALUES (lower(hex(randomblob(16))), ?1, ?2, ?3, 'queued', 0, 0)",
        )
        .bind(kind)
        .bind(scope)
        .bind(slot)
        .execute(database)
        .await
        .unwrap();
    }

    async fn job_status(database: &SqlitePool, kind: &str) -> (String, Option<String>) {
        sqlx::query_as("SELECT status, error_code FROM jobs WHERE kind = ?1")
            .bind(kind)
            .fetch_one(database)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn poll_publishes_current_slots_and_supersedes_stale_ones() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("scheduler.sqlite")).await;
        let database = database.unwrap();
        add_user(&database, "alice").await;
        let now = clock().unwrap();
        let hour_ms = {
            let mut connection = database.acquire().await.unwrap();
            slot_hour_ms(&mut connection).await.unwrap()
        };
        add_job(&database, "daily_mix", "alice", &daily_slot(now, hour_ms)).await;
        add_job(
            &database,
            "weekly_releases",
            "alice",
            &weekly_slot(now, hour_ms),
        )
        .await;
        add_job(&database, "thematic", "alice", "2000-01-01").await;
        add_job(&database, "taste_refresh", "alice", "current").await;
        poll(&database).await.unwrap();

        assert_eq!(job_status(&database, "daily_mix").await.0, "succeeded");
        assert_eq!(
            job_status(&database, "weekly_releases").await.0,
            "succeeded"
        );
        assert_eq!(job_status(&database, "thematic").await.0, "superseded");
        assert_eq!(job_status(&database, "taste_refresh").await.0, "queued");

        // Снимки текущего слота опубликованы, устаревший слот — нет.
        let runs: Vec<(String, String)> = sqlx::query_as(
            "SELECT kind, slot FROM recommendation_runs WHERE user_id = 'alice' ORDER BY kind",
        )
        .fetch_all(&database)
        .await
        .unwrap();
        assert_eq!(
            runs,
            [
                ("daily_mix".to_owned(), daily_slot(now, hour_ms)),
                ("weekly_releases".to_owned(), weekly_slot(now, hour_ms)),
            ]
        );
    }

    #[tokio::test]
    async fn failed_publish_backs_off_and_keeps_the_fence() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("scheduler.sqlite")).await;
        let database = database.unwrap();
        add_user(&database, "alice").await;
        sqlx::query(
            "CREATE TRIGGER reject_runs BEFORE INSERT ON recommendation_runs
             BEGIN SELECT RAISE(ABORT, 'test failure'); END",
        )
        .execute(&database)
        .await
        .unwrap();
        let now = clock().unwrap();
        let hour_ms = {
            let mut connection = database.acquire().await.unwrap();
            slot_hour_ms(&mut connection).await.unwrap()
        };
        add_job(&database, "daily_mix", "alice", &daily_slot(now, hour_ms)).await;
        poll(&database).await.unwrap();

        let (status, error_code): (String, Option<String>) =
            job_status(&database, "daily_mix").await;
        assert_eq!(
            (status.as_str(), error_code.as_deref()),
            ("retry", Some("SNAPSHOT_PUBLISH_FAILED"))
        );
        let (attempt, fence): (i64, i64) =
            sqlx::query_as("SELECT attempt, fence FROM jobs WHERE kind = 'daily_mix'")
                .fetch_one(&database)
                .await
                .unwrap();
        assert_eq!((attempt, fence), (1, 1));
        let next: i64 =
            sqlx::query_scalar("SELECT next_attempt_at FROM jobs WHERE kind = 'daily_mix'")
                .fetch_one(&database)
                .await
                .unwrap();
        assert!((clock().unwrap() + 60_000..=clock().unwrap() + 66_000).contains(&next));
    }

    #[tokio::test]
    async fn poll_creates_a_verified_backup_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
            .await
            .unwrap();
        let backup_id = "11111111-1111-4111-8111-111111111111";
        let schema_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
            .fetch_one(&database)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO backups (id, created_at, state, schema_version, filename)
             VALUES (?1, 0, 'queued', ?2, ?3)",
        )
        .bind(backup_id)
        .bind(schema_version)
        .bind(format!("{backup_id}.sqlite"))
        .execute(&database)
        .await
        .unwrap();
        add_job(&database, BACKUP_JOB_KIND, "global", backup_id).await;
        poll(&database).await.unwrap();

        assert_eq!(job_status(&database, BACKUP_JOB_KIND).await.0, "succeeded");
        let (state, size, sha256): (String, Option<i64>, Option<String>) =
            sqlx::query_as("SELECT state, size_bytes, sha256 FROM backups WHERE id = ?1")
                .bind(backup_id)
                .fetch_one(&database)
                .await
                .unwrap();
        assert_eq!(state, "ready");
        assert!(size.unwrap() > 0);
        assert_eq!(sha256.unwrap().len(), 64);
        assert!(directory
            .path()
            .join("backups")
            .join(format!("{backup_id}.sqlite"))
            .exists());
    }

    #[tokio::test]
    async fn exhausted_backup_attempts_close_job_and_row_together() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
            .await
            .unwrap();
        let backup_id = "22222222-2222-4222-8222-222222222222";
        sqlx::query(
            "INSERT INTO backups (id, created_at, state, schema_version, filename)
             VALUES (?1, 0, 'queued', 1, ?2)",
        )
        .bind(backup_id)
        .bind(format!("{backup_id}.sqlite"))
        .execute(&database)
        .await
        .unwrap();
        add_job(&database, BACKUP_JOB_KIND, "global", backup_id).await;
        let job = claim_global(&database, clock().unwrap(), BACKUP_JOB_KIND)
            .await
            .unwrap()
            .unwrap();
        fail_backup(&database, &job, clock().unwrap())
            .await
            .unwrap();

        assert_eq!(job_status(&database, BACKUP_JOB_KIND).await.0, "failed");
        let (state, error_code): (String, Option<String>) =
            sqlx::query_as("SELECT state, error_code FROM backups WHERE id = ?1")
                .bind(backup_id)
                .fetch_one(&database)
                .await
                .unwrap();
        assert_eq!(
            (state.as_str(), error_code.as_deref()),
            ("failed", Some(BACKUP_ERROR))
        );
    }

    // Сутки 2026-01-01 в миллисекундах UTC: 1 767 225 600 000 .. 1 767 312 000 000.
    const DAY_START: i64 = 1_767_225_600_000;
    const NEXT_DAY_START: i64 = DAY_START + 86_400_000;

    // Аккаунт с устройством, двумя записями и двумя попытками воспроизведения:
    // первая целиком внутри суток, вторая пересекает полночь UTC.
    async fn add_listening_fixture(database: &SqlitePool) {
        add_user(database, "bob").await;
        sqlx::query(
            "INSERT INTO devices (id, user_id, name, platform, last_seen)
             VALUES ('dev-bob', 'bob', 'desktop', 'windows', 0)",
        )
        .execute(database)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision)
             VALUES ('rec-1', 'One', 'one', 60000, 'master', 0, 0, 1),
                    ('rec-2', 'Two', 'two', 30000, 'master', 0, 0, 1)",
        )
        .execute(database)
        .await
        .unwrap();
        for (event, attempt, recording, played_ms, wall_at, terminal, replay_of) in [
            (
                "ev-a",
                "att-a",
                "rec-1",
                30_000,
                DAY_START + 90_000,
                "skip",
                None,
            ),
            (
                "ev-b",
                "att-b",
                "rec-2",
                30_000,
                NEXT_DAY_START + 20_000,
                "finish",
                Some("att-a"),
            ),
        ] {
            sqlx::query(
                "INSERT INTO listening_events
                   (device_id, event_id, user_id, attempt_id, recording_id, seq, wall_at, received_at, payload)
                 VALUES ('dev-bob', ?1, 'bob', ?2, ?3, 1, ?4, 0, ?5)",
            )
            .bind(event)
            .bind(attempt)
            .bind(recording)
            .bind(wall_at)
            .bind(format!(r#"{{"played_ms": {played_ms}}}"#))
            .execute(database)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO listening_intervals
                   (user_id, device_id, attempt_id, recording_id, seq, started_at, ended_at)
                 VALUES ('bob', 'dev-bob', ?1, ?2, 1, ?3, ?4)",
            )
            .bind(attempt)
            .bind(recording)
            .bind(wall_at - played_ms)
            .bind(wall_at)
            .execute(database)
            .await
            .unwrap();
            let mut query = sqlx::query(
                "INSERT INTO playback_attempts
                   (device_id, attempt_id, user_id, recording_id, first_seq, started_at, ended_at,
                    listened_ms, duration_seq, duration_ms, unique_ms, union_ranges, context, terminal, replay_of)
                 VALUES ('dev-bob', ?1, 'bob', ?2, 1, ?3, ?4, 30000, 1, ?5, 30000, '[]', '{}', ?6, ?7)",
            )
            .bind(attempt)
            .bind(recording)
            .bind(wall_at - played_ms)
            .bind(wall_at)
            .bind(if recording == "rec-1" { 60_000 } else { 30_000 })
            .bind(terminal);
            query = match replay_of {
                Some(source) => query.bind(source),
                None => query.bind(None::<String>),
            };
            query.execute(database).await.unwrap();
        }
    }

    async fn dirty_days(database: &SqlitePool) -> Vec<String> {
        sqlx::query_scalar("SELECT day FROM listening_dirty_days ORDER BY day")
            .fetch_all(database)
            .await
            .unwrap()
    }

    async fn mark_day_dirty(database: &SqlitePool, user: &str, day: &str) {
        sqlx::query(
            "INSERT INTO listening_dirty_days (user_id, day, marked_at) VALUES (?1, ?2, 0)
             ON CONFLICT (user_id, day) DO NOTHING",
        )
        .bind(user)
        .bind(day)
        .execute(database)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn poll_recomputes_dirty_days_from_the_source_events() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
            .await
            .unwrap();
        add_listening_fixture(&database).await;
        // Испорченный агрегат: завышенное время по rec-1 и лишняя строка по записи,
        // которой нет в источниках.
        sqlx::query(
            "INSERT INTO listening_daily
               (user_id, day, dimension, bucket, listened_ms, qualified, skips, full, repeats)
             VALUES ('bob', '2026-01-01', 'recording', 'rec-1', 90000, 4, 0, 0, 0),
                    ('bob', '2026-01-01', 'recording', 'rec-9', 1000, 1, 0, 0, 0)",
        )
        .execute(&database)
        .await
        .unwrap();
        mark_day_dirty(&database, "bob", "2026-01-01").await;

        poll(&database).await.unwrap();

        assert_eq!(
            job_status(&database, AGGREGATE_JOB_KIND).await.0,
            "succeeded"
        );
        // Пересчёт берёт время из интервалов с обрезкой по полночи, а счётчики —
        // из попыток по дню старта; строка без источника удалена.
        let rows: Vec<(String, i64, i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT bucket, listened_ms, qualified, skips, full, repeats
             FROM listening_daily WHERE user_id = 'bob' AND day = '2026-01-01' ORDER BY bucket",
        )
        .fetch_all(&database)
        .await
        .unwrap();
        assert_eq!(
            rows,
            [
                ("rec-1".to_owned(), 30_000, 1, 0, 0, 0),
                ("rec-2".to_owned(), 10_000, 1, 0, 1, 1),
            ]
        );
        assert!(dirty_days(&database).await.is_empty());
    }

    #[tokio::test]
    async fn aggregate_queue_follows_the_dirty_day_marks() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
            .await
            .unwrap();
        add_listening_fixture(&database).await;

        // Пока нет грязных суток, поллер не создаёт задачу агрегата.
        poll(&database).await.unwrap();
        let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = ?1")
            .bind(AGGREGATE_JOB_KIND)
            .fetch_one(&database)
            .await
            .unwrap();
        assert_eq!(jobs, 0);

        mark_day_dirty(&database, "bob", "2026-01-02").await;
        poll(&database).await.unwrap();
        assert_eq!(
            job_status(&database, AGGREGATE_JOB_KIND).await.0,
            "succeeded"
        );
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT bucket, listened_ms FROM listening_daily
             WHERE user_id = 'bob' AND day = '2026-01-02' ORDER BY bucket",
        )
        .fetch_all(&database)
        .await
        .unwrap();
        assert_eq!(rows, [("rec-2".to_owned(), 20_000)]);

        // Новая метка переоткрывает ту же строку задачи вместо новой очереди,
        // а живую задачу постановка не трогает.
        mark_day_dirty(&database, "bob", "2026-01-02").await;
        poll(&database).await.unwrap();
        let (count, status, attempt): (i64, String, i64) =
            sqlx::query_as("SELECT count(*), max(status), max(attempt) FROM jobs WHERE kind = ?1")
                .bind(AGGREGATE_JOB_KIND)
                .fetch_one(&database)
                .await
                .unwrap();
        assert_eq!((count, status.as_str(), attempt), (1, "succeeded", 1));
        assert!(dirty_days(&database).await.is_empty());
    }

    // Пользователь с историей прослушивания и каталогом: две записи одного
    // ведущего исполнителя (cap), третья — у другого исполнителя и с лайком.
    async fn add_radio_seed_fixture(database: &SqlitePool, day: &str) {
        add_user(database, "carol").await;
        sqlx::query(
            "INSERT INTO devices (id, user_id, name, platform, last_seen)
             VALUES ('dev-carol', 'carol', 'desktop', 'windows', 0)",
        )
        .execute(database)
        .await
        .unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "INSERT INTO artists (id, name, sort_key, country, created_at) VALUES
                ('art-1', 'Aria', 'aria', NULL, 1),
                ('art-2', 'Sega', 'sega', NULL, 1),
                ('art-3', 'Nova', 'nova', NULL, 1);
             INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision) VALUES
                ('rec-1', 'One', 'one', 60000, 'master', 0, 1, 1),
                ('rec-2', 'Two', 'two', 60000, 'master', 0, 1, 1),
                ('rec-3', 'Three', 'three', 60000, 'master', 0, 1, 1),
                ('rec-4', 'Four', 'four', 60000, 'master', 0, 1, 1);
             INSERT INTO recording_credits (recording_id, position, artist_id, role) VALUES
                ('rec-1', 0, 'art-1', 'credited'),
                ('rec-2', 0, 'art-1', 'credited'),
                ('rec-3', 0, 'art-2', 'credited'),
                ('rec-4', 0, 'art-3', 'credited');
             INSERT INTO release_groups (id, title, sort_key, type, first_date, date_precision, created_at) VALUES
                ('grp-1', 'One', 'one', 'single', '{day}', 'day', 1),
                ('grp-2', 'Two', 'two', 'single', '{day}', 'day', 1),
                ('grp-3', 'Three', 'three', 'single', '{day}', 'day', 1),
                ('grp-4', 'Four', 'four', 'single', '{day}', 'day', 1);
             INSERT INTO releases (id, group_id, title, release_date, date_precision, territory, cover_ref, revision) VALUES
                ('rel-1', 'grp-1', 'One', '{day}', 'day', NULL, NULL, 1),
                ('rel-2', 'grp-2', 'Two', '{day}', 'day', NULL, NULL, 1),
                ('rel-3', 'grp-3', 'Three', '{day}', 'day', NULL, NULL, 1),
                ('rel-4', 'grp-4', 'Four', '{day}', 'day', NULL, NULL, 1);
             INSERT INTO release_tracks (release_id, disc, position, recording_id) VALUES
                ('rel-1', 1, 1, 'rec-1'),
                ('rel-2', 1, 1, 'rec-2'),
                ('rel-3', 1, 1, 'rec-3'),
                ('rel-4', 1, 1, 'rec-4');
             INSERT INTO device_availability (user_id, device_id, recording_id, state, version, checked_at) VALUES
                ('carol', 'dev-carol', 'rec-1', 'available', 1, 1),
                ('carol', 'dev-carol', 'rec-2', 'available', 1, 1),
                ('carol', 'dev-carol', 'rec-3', 'available', 1, 1),
                ('carol', 'dev-carol', 'rec-4', 'available', 1, 1);
             INSERT INTO likes (user_id, entity_id, active, version, changed_at) VALUES
                ('carol', 'rec-3', 1, 1, 1);
             INSERT INTO listening_daily (user_id, day, dimension, bucket, listened_ms, qualified, skips, full, repeats) VALUES
                ('carol', '{day}', 'recording', 'rec-1', 120000, 2, 0, 2, 1),
                ('carol', '{day}', 'recording', 'rec-2', 20000, 1, 0, 0, 0),
                ('carol', '{day}', 'recording', 'rec-3', 60000, 1, 1, 1, 0);",
        )))
        .execute(database)
        .await
        .unwrap();
    }

    async fn daily_seed_rows(database: &SqlitePool) -> Vec<(String, String)> {
        sqlx::query_as(
            "SELECT seed_kind, seed_id FROM radio_stations
             WHERE user_id = 'carol' AND source = 'daily' ORDER BY seed_kind, seed_id",
        )
        .fetch_all(database)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn radio_seeds_materializes_daily_station_carousels() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
            .await
            .unwrap();
        let now = clock().unwrap();
        let day = daily_slot(now, 0);
        add_radio_seed_fixture(&database, &day).await;
        // Станция, запущенная пользователем, остаётся независимо от семян;
        // устаревшая daily-станция (rec-4 без истории) будет удалена.
        sqlx::raw_sql(sqlx::AssertSqlSafe(
            "INSERT INTO radio_stations (id, user_id, seed_kind, seed_id, config_version, created_at, updated_at, source)
             VALUES ('st-user', 'carol', 'recording', 'rec-2', 'recommendations-v1', 1, 1, 'user'),
                    ('st-stale', 'carol', 'recording', 'rec-4', 'recommendations-v1', 1, 1, 'daily');",
        ))
        .execute(&database)
        .await
        .unwrap();
        let hour_ms = {
            let mut connection = database.acquire().await.unwrap();
            slot_hour_ms(&mut connection).await.unwrap()
        };
        add_job(&database, "radio_seeds", "carol", &daily_slot(now, hour_ms)).await;
        poll(&database).await.unwrap();

        assert_eq!(job_status(&database, "radio_seeds").await.0, "succeeded");
        // Не более одного семени-записи на ведущего исполнителя: rec-2 уступает
        // rec-1; исполнитель представлен art-1 и art-2.
        assert_eq!(
            daily_seed_rows(&database).await,
            [
                ("artist".to_owned(), "art-1".to_owned()),
                ("artist".to_owned(), "art-2".to_owned()),
                ("recording".to_owned(), "rec-1".to_owned()),
                ("recording".to_owned(), "rec-3".to_owned()),
            ]
        );
        let user_station: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM radio_stations WHERE id = 'st-user' AND source = 'user'",
        )
        .fetch_one(&database)
        .await
        .unwrap();
        assert_eq!(user_station, 1);
        let stale_left: i64 =
            sqlx::query_scalar("SELECT count(*) FROM radio_stations WHERE id = 'st-stale'")
                .fetch_one(&database)
                .await
                .unwrap();
        assert_eq!(stale_left, 0);

        // Карусели построены: у записи-семени семя открывает карусель.
        let built: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM radio_stations
             WHERE user_id = 'carol' AND source = 'daily' AND carousel_updated_at IS NOT NULL",
        )
        .fetch_one(&database)
        .await
        .unwrap();
        assert_eq!(built, 4);
        let items: Vec<(i64, String)> = sqlx::query_as(
            "SELECT position, recording_id FROM radio_station_items
             WHERE station_id = (SELECT id FROM radio_stations
                                 WHERE user_id = 'carol' AND source = 'daily'
                                   AND seed_kind = 'recording' AND seed_id = 'rec-1')
             ORDER BY position",
        )
        .fetch_all(&database)
        .await
        .unwrap();
        assert!(!items.is_empty());
        assert_eq!(items[0], (0, "rec-1".to_owned()));
        assert_eq!(items.len(), 4);
        // Карусельные выдачи попадают в историю выдач радио (не в прослушивание).
        let issued: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM recommendation_issuances WHERE user_id = 'carol' AND mechanism = 'radio'",
        )
        .fetch_one(&database)
        .await
        .unwrap();
        assert!(issued > 0);

        // Повтор в том же слоте не перестраивает карусели раньше 72 часов и
        // оставляет набор семян тем же.
        let before: Vec<i64> = sqlx::query_scalar(
            "SELECT carousel_updated_at FROM radio_stations
             WHERE user_id = 'carol' AND source = 'daily' ORDER BY id",
        )
        .fetch_all(&database)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE jobs SET status = 'queued', next_attempt_at = 0 WHERE kind = 'radio_seeds'",
        )
        .execute(&database)
        .await
        .unwrap();
        poll(&database).await.unwrap();
        let after: Vec<i64> = sqlx::query_scalar(
            "SELECT carousel_updated_at FROM radio_stations
             WHERE user_id = 'carol' AND source = 'daily' ORDER BY id",
        )
        .fetch_all(&database)
        .await
        .unwrap();
        assert_eq!(before, after);
        assert_eq!(daily_seed_rows(&database).await.len(), 4);
    }

    #[tokio::test]
    async fn radio_seeds_without_history_and_stale_slot() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
            .await
            .unwrap();
        add_user(&database, "carol").await;
        let now = clock().unwrap();
        let hour_ms = {
            let mut connection = database.acquire().await.unwrap();
            slot_hour_ms(&mut connection).await.unwrap()
        };
        // Устаревший слот закрывается как superseded, текущий — без семян:
        // карусель пуста, доступен ручной старт (docs/RADIO.md).
        add_job(&database, "radio_seeds", "carol", "2000-01-01").await;
        poll(&database).await.unwrap();
        assert_eq!(job_status(&database, "radio_seeds").await.0, "superseded");
        add_job(&database, "radio_seeds", "carol", &daily_slot(now, hour_ms)).await;
        poll(&database).await.unwrap();
        assert_eq!(job_status(&database, "radio_seeds").await.0, "succeeded");
        assert!(daily_seed_rows(&database).await.is_empty());
    }
}
