// Агрегаты слушания (docs/SCHEDULER.md): поллер сам ставит задачу, когда появляются
// метки грязных суток, и пакетной сверкой пересчитывает эти сутки заново из
// источников слушания.

use sqlx::SqlitePool;
use uuid::Uuid;

use crate::recommendations::{daily_slot, slot_hour_ms};

use super::{clock, queue, queue::Claimed};

pub(super) const AGGREGATE_JOB_KIND: &str = "listening_aggregate";
pub(super) const AGGREGATE_ERROR: &str = "LISTENING_AGGREGATE_FAILED";

// Одна попытка пересчитывает не больше стольких суток: остальные дождутся
// следующего цикла, чтобы пакетная сверка не удерживала очередь.
const BATCH: i64 = 200;

// Агрегаты слушания: поллер сам ставит задачу, когда появились грязные сутки
// (docs/SCHEDULER.md). Слот — дневной, как у ручной постановки из admin API,
// поэтому администратор и поллер работают с одной строкой задачи. Живую задачу
// постановка не переоткрывает, чтобы не сбрасывать attempt и аренду.
pub(super) async fn enqueue(database: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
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
    queue::enqueue(
        database,
        &Uuid::new_v4().to_string(),
        AGGREGATE_JOB_KIND,
        "global",
        &slot,
        now,
    )
    .await
}

// Пакетная сверка агрегатов слушания (docs/SCHEDULER.md): грязные сутки
// пересчитываются заново из источников — прослушанное время берётся из
// listening_intervals с обрезкой по границе суток UTC, счётчики попыток — из
// playback_attempts по дню старта попытки. Строка дня удаляется до вставки,
// поэтому испорченное инкрементальной правкой значение не переживает пересчёт,
// а нулевые строки не накапливаются.
pub(super) async fn process(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease = queue::owns_lease(&mut transaction, job, now).await?;
    if !owns_lease {
        return transaction.commit().await;
    }
    let marks: Vec<(String, String)> = sqlx::query_as(
        "SELECT user_id, day FROM listening_dirty_days ORDER BY day, user_id LIMIT ?1",
    )
    .bind(BATCH)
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
    queue::complete(&mut transaction, job, now).await?;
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
