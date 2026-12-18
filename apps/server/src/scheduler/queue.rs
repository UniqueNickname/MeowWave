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
}

// Ошибка снимка, не связанного с бэкапами и агрегатами (поллер подставляет её
// в повтор для задач рекомендаций и радио).
pub(super) const SNAPSHOT_ERROR: &str = "SNAPSHOT_PUBLISH_FAILED";

// Снимки рекомендаций и семян радио: scope — пользователь,
// только активные аккаунты (docs/SCHEDULER.md).
const CLAIM_SNAPSHOTS: &str =
    "UPDATE jobs SET status = 'running', fence = fence + 1, attempt = attempt + 1,
       last_started_at = ?1, lease_until = ?2
     WHERE id = (
       SELECT j.id FROM jobs j JOIN users u ON u.id = j.scope
       WHERE j.kind IN ('daily_mix', 'weekly_releases', 'thematic', 'radio_seeds') AND u.status = 'active'
         AND ((j.status IN ('queued', 'retry') AND j.next_attempt_at <= ?1)
              OR (j.status = 'running' AND j.lease_until <= ?1))
       ORDER BY j.next_attempt_at, j.id LIMIT 1
     )
     RETURNING id, kind, scope, slot, fence, attempt, generation_revision";

// Глобальные задачи (агрегаты, снимки БД): выбор только по kind, scope не проверяется.
const CLAIM_GLOBAL: &str =
    "UPDATE jobs SET status = 'running', fence = fence + 1, attempt = attempt + 1,
       last_started_at = ?1, lease_until = ?2
     WHERE id = (
       SELECT j.id FROM jobs j
       WHERE j.kind = ?3
         AND ((j.status IN ('queued', 'retry') AND j.next_attempt_at <= ?1)
              OR (j.status = 'running' AND j.lease_until <= ?1))
       ORDER BY j.next_attempt_at, j.id LIMIT 1
     )
     RETURNING id, kind, scope, slot, fence, attempt, generation_revision";

pub(super) async fn claim(database: &SqlitePool, now: i64) -> Result<Option<Claimed>, sqlx::Error> {
    sqlx::query_as(CLAIM_SNAPSHOTS)
        .bind(now)
        .bind(now + LEASE_MS)
        .fetch_optional(database)
        .await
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

// Проверяет под началом IMMEDIATE-транзакции, что исполнитель по-прежнему
// владеет живой арендой задачи: иначе обработчик ничего не пишет.
pub(super) async fn owns_lease(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Claimed,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let owns: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3)",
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
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE jobs SET status = 'superseded', lease_until = NULL WHERE id = ?1 AND fence = ?2",
    )
    .bind(&job.id)
    .bind(job.fence)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

// Успех под fence: lease снимается, ошибка очищается.
pub(super) async fn complete(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Claimed,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE jobs SET status = 'succeeded', succeeded_at = ?3, lease_until = NULL,
           error_code = NULL
         WHERE id = ?1 AND fence = ?2 AND status = 'running'",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}
