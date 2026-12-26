// Механика очереди jobs (docs/SCHEDULER.md): выдача задач поллеру (claim),
// аренда lease и счётчик fence, защищающий от параллельных исполнителей,
// повтор с backoff и разбросом, закрытие устаревших задач (superseded) и итог
// исполнения под тем же fence — им исполнитель подтверждает владение задачей.

use sqlx::SqlitePool;

const LEASE_MS: i64 = 90_000;

#[derive(sqlx::FromRow)]
pub(super) struct Claimed {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) scope: String,
    pub(super) slot: String,
    pub(super) fence: i64,
    pub(super) attempt: i64,
    pub(super) generation_revision: i64,
    pub(super) manual_priority: bool,
}

// Ошибка снимка, не связанного с бэкапами и агрегатами (поллер подставляет её
// в повтор для задач рекомендаций и радио).
pub(super) const SNAPSHOT_ERROR: &str = "SNAPSHOT_PUBLISH_FAILED";

// Снимки рекомендаций и семян радио: scope — пользователь,
// только активные аккаунты (docs/SCHEDULER.md).
const CLAIM_SNAPSHOTS: &str =
    "UPDATE jobs SET status='running', fence=fence+1, attempt=attempt+1,
       last_started_at=?1, lease_until=?2, finished_at=NULL
     WHERE id=(
       SELECT j.id FROM jobs j JOIN users u ON u.id=j.scope CROSS JOIN recommendation_dispatch d
       WHERE j.kind IN ('daily_mix','weekly_releases','thematic','acoustic','discovery','forgotten','radio_seeds','radio_recording','radio_artist','radio_snapshots')
         AND u.status='active' AND d.available_at<=?1 AND j.cancellation_requested_at IS NULL
         AND (NOT ?3 OR j.kind<>'weekly_releases' OR EXISTS(
             SELECT 1 FROM recommendation_weekly_preparation p WHERE p.slot=j.slot
              AND p.request_key=CASE WHEN j.manual_priority
                    THEN 'manual/'||j.id||'/'||j.generation_revision ELSE 'automatic' END
              AND (p.finished_at IS NOT NULL OR p.started_at<=?1-90000)
         ))
         AND NOT EXISTS (SELECT 1 FROM jobs prep WHERE prep.kind='recommendation_prepare'
                         AND prep.status='running' AND prep.lease_until>?1)
         AND (SELECT count(*) FROM jobs live WHERE live.status='running' AND live.lease_until>?1
             AND live.kind IN ('daily_mix','weekly_releases','thematic','acoustic','discovery','forgotten','radio_seeds',
                               'radio_recording','radio_artist','radio_snapshots')) < d.max_concurrent
         AND NOT EXISTS (
             SELECT 1 FROM jobs live WHERE live.status='running' AND live.lease_until>?1
                AND live.scope=j.scope AND (live.kind=j.kind OR
                  (live.kind IN ('radio_seeds','radio_recording','radio_artist','radio_snapshots')
                   AND j.kind IN ('radio_seeds','radio_recording','radio_artist','radio_snapshots')))
         )
         AND ((j.status IN ('queued','retry') AND j.next_attempt_at<=?1)
              OR (j.status='running' AND j.lease_until<=?1))
       ORDER BY CASE WHEN d.manual_streak<3 THEN j.manual_priority ELSE 1-j.manual_priority END DESC,
                j.next_attempt_at,j.id LIMIT 1
     )
     RETURNING id,kind,scope,slot,fence,attempt,generation_revision,manual_priority";

// Глобальные задачи (агрегаты, снимки БД): выбор только по kind, scope не проверяется.
const CLAIM_GLOBAL: &str =
    "UPDATE jobs SET status = 'running', fence = fence + 1, attempt = attempt + 1,
       last_started_at = ?1, lease_until = ?2, finished_at=NULL
     WHERE id = (
       SELECT j.id FROM jobs j
       WHERE j.kind = ?3 AND (?3<>'recommendation_prepare'
         OR ((SELECT available_at FROM recommendation_dispatch WHERE id=1)<=?1 AND NOT EXISTS (
          SELECT 1 FROM jobs live WHERE live.status='running' AND live.lease_until>?1
            AND live.kind IN ('daily_mix','weekly_releases','thematic','acoustic','discovery','forgotten','radio_seeds',
                              'radio_recording','radio_artist','radio_snapshots','recommendation_prepare')
         )))
         AND ((j.status IN ('queued', 'retry') AND j.next_attempt_at <= ?1)
              OR (j.status = 'running' AND j.lease_until <= ?1))
       ORDER BY j.next_attempt_at, j.id LIMIT 1
     )
     RETURNING id, kind, scope, slot, fence, attempt, generation_revision, manual_priority";

#[cfg(test)]
pub(super) async fn claim(database: &SqlitePool, now: i64) -> Result<Option<Claimed>, sqlx::Error> {
    claim_prepared(database, now, false).await
}

pub(super) async fn claim_prepared(
    database: &SqlitePool,
    now: i64,
    require_weekly_preparation: bool,
) -> Result<Option<Claimed>, sqlx::Error> {
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    // An abandoned cancellation must not become runnable after the lease expires.
    sqlx::query(
        "UPDATE jobs SET status='superseded',finished_at=?1,lease_until=NULL,
                         error_code='JOB_CANCELLED',pending_rerun=0
         WHERE status='running' AND cancellation_requested_at IS NOT NULL AND lease_until<=?1",
    )
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let job: Option<Claimed> = sqlx::query_as(CLAIM_SNAPSHOTS)
        .bind(now)
        .bind(now + LEASE_MS)
        .bind(require_weekly_preparation)
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(job) = &job {
        sqlx::query(
            "UPDATE recommendation_dispatch
            SET manual_streak=CASE WHEN ? THEN min(3,manual_streak+1) ELSE 0 END WHERE id=1",
        )
        .bind(job.manual_priority)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(job)
}

pub(super) async fn claim_global(
    database: &SqlitePool,
    now: i64,
    kind: &str,
) -> Result<Option<Claimed>, sqlx::Error> {
    sqlx::query_as(CLAIM_GLOBAL)
        .bind(now)
        .bind(now + LEASE_MS)
        .bind(kind)
        .fetch_optional(database)
        .await
}

// Постановка задачи вне очереди: строка (kind, scope, slot) одна; живую задачу
// постановка не переоткрывает, чтобы не сбрасывать attempt и аренду
// (docs/SCHEDULER.md).
pub(super) async fn enqueue(
    database: &SqlitePool,
    id: &str,
    kind: &str,
    scope: &str,
    slot: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         VALUES (?1, ?2, ?3, ?4, 'queued', ?5, ?5)
         ON CONFLICT (kind, scope, slot) DO UPDATE SET
           status = 'queued', scheduled_at = excluded.scheduled_at,
           next_attempt_at = excluded.next_attempt_at, attempt = 0,
           error_code = NULL, lease_until = NULL
         WHERE jobs.status IN ('succeeded', 'failed', 'superseded')",
    )
    .bind(id)
    .bind(kind)
    .bind(scope)
    .bind(slot)
    .bind(now)
    .execute(database)
    .await?;
    Ok(())
}

// Повтор с backoff 1/5/15/60 мин и разбросом до 10% (docs/SCHEDULER.md):
// переход засчитывается только владельцу живой аренды под тем же fence.
pub(super) async fn retry(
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
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let updated = sqlx::query(
        "UPDATE jobs SET status = 'retry', lease_until = NULL, error_code = ?5, finished_at=?3,
           next_attempt_at = ?4 + abs(random() % (?6 / 10 + 1))
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3
           AND cancellation_requested_at IS NULL",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .bind(now + delay)
    .bind(error_code)
    .bind(delay)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() > 0 {
        release_budget(&mut tx, job, now).await?;
    }
    tx.commit().await
}

// Проверяет под началом IMMEDIATE-транзакции, что исполнитель по-прежнему
// владеет живой арендой задачи: иначе обработчик ничего не пишет.
pub(super) async fn owns_lease(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Claimed,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let owns: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3
           AND cancellation_requested_at IS NULL)",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .fetch_one(&mut **transaction)
    .await?;
    Ok(owns)
}

// Закрывает задачу как superseded под тем же fence и снимает lease:
// пропущенный слот не выполняется задним числом (docs/SCHEDULER.md).
pub(super) async fn supersede(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Claimed,
    now: i64,
) -> Result<(), sqlx::Error> {
    let updated = sqlx::query(
        "UPDATE jobs SET status='superseded', lease_until=NULL, pending_rerun=0,
         finished_at=?3 WHERE id=?1 AND fence=?2",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    if updated.rows_affected() > 0 {
        release_budget(transaction, job, now).await?;
    }
    Ok(())
}

// Успех под fence: lease снимается, ошибка очищается.
pub(super) async fn complete(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Claimed,
    now: i64,
) -> Result<(), sqlx::Error> {
    let updated = sqlx::query(
        "UPDATE jobs SET status=CASE pending_rerun WHEN 1 THEN 'queued' ELSE 'succeeded' END,
           succeeded_at=?3, finished_at=?3, lease_until=NULL,error_code=NULL,
           enqueued_at=CASE pending_rerun WHEN 1 THEN ?3 ELSE enqueued_at END,
           next_attempt_at=CASE pending_rerun WHEN 1 THEN ?3 ELSE next_attempt_at END,
           generation_revision=generation_revision+pending_rerun,
           manual_priority=CASE pending_rerun WHEN 1 THEN 1 ELSE manual_priority END,
           attempt=CASE pending_rerun WHEN 1 THEN 0 ELSE attempt END, pending_rerun=0
         WHERE id=?1 AND fence=?2 AND status='running'",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    if updated.rows_affected() > 0 {
        release_budget(transaction, job, now).await?;
    }
    Ok(())
}

pub(super) async fn finish_cancellation(
    database: &SqlitePool,
    job: &Claimed,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query(
        "UPDATE jobs SET status='superseded',error_code='JOB_CANCELLED',finished_at=?3,
                         lease_until=NULL,pending_rerun=0
         WHERE id=?1 AND fence=?2 AND status='running' AND cancellation_requested_at IS NOT NULL",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let cancelled = result.rows_affected() > 0;
    if cancelled {
        release_budget(&mut tx, job, now).await?;
    }
    tx.commit().await?;
    Ok(cancelled)
}

pub(super) async fn continue_at(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Claimed,
    now: i64,
    next: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE jobs SET status='queued',lease_until=NULL,next_attempt_at=?3,attempt=0,finished_at=?4
                 WHERE id=?1 AND fence=?2 AND status='running'",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(next)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    release_budget(tx, job, now).await
}

async fn release_budget(
    transaction: &mut sqlx::SqliteConnection,
    job: &Claimed,
    now: i64,
) -> Result<(), sqlx::Error> {
    if super::snapshot_schedule::KINDS.contains(&job.kind.as_str())
        || matches!(
            job.kind.as_str(),
            "radio_seeds" | "recommendation_prepare" | super::radio::KIND
        )
    {
        sqlx::query("UPDATE recommendation_dispatch SET available_at=?+pause_ms WHERE id=1")
            .bind(now)
            .execute(transaction)
            .await?;
    }
    Ok(())
}
