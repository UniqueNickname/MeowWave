// Исполнение задач снимков рекомендаций и семян радио (docs/SCHEDULER.md):
// обработчик подтверждает аренду, закрывает устаревший слот как superseded
// и публикует снимок текущего слота ленивой публикацией recommendations.

use sqlx::SqlitePool;
use uuid::Uuid;

use crate::auth::ActiveAccount;
use crate::recommendations::{current_slots, CollectionKind};

use super::{clock, queue, queue::Claimed};

pub(super) async fn enqueue(database: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
    let mut connection = database.acquire().await?;
    let slots = current_slots(&mut connection, now).await?;
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         SELECT lower(hex(randomblob(16))), r.kind, u.id, r.slot, 'queued', ?3, ?3
         FROM users u JOIN recommendation_readiness ready ON ready.id=u.id CROSS JOIN (
             SELECT 'daily_mix' AS kind, ?1 AS slot
             UNION ALL SELECT 'weekly_releases', ?2
             UNION ALL SELECT 'radio_seeds', ?1
             UNION ALL SELECT 'thematic', ?4
         ) r WHERE u.status = 'active'
         AND (r.kind = 'radio_seeds' OR ready.has_signals OR ready.created_at <= ?3-86400000)
         AND (
           NOT EXISTS (SELECT 1 FROM jobs j WHERE j.kind = r.kind AND j.scope = u.id AND j.slot = r.slot)
           OR (r.kind = 'weekly_releases' AND NOT EXISTS (
                SELECT 1 FROM recommendation_runs w JOIN recommendation_release_revision revision
                  ON revision.singleton = 1 AND revision.revision = w.release_catalog_revision
                WHERE w.user_id = u.id AND w.kind = r.kind AND w.slot = r.slot
                  AND (w.published_at > ?3-900000 OR EXISTS (
                    SELECT 1 FROM recommendation_run_items i WHERE i.run_id = w.id))
           ))
           OR (r.kind = 'daily_mix' AND NOT EXISTS (
                SELECT 1 FROM recommendation_runs w
                WHERE w.user_id = u.id AND w.kind = r.kind AND w.slot = r.slot
                  AND EXISTS (SELECT 1 FROM recommendation_run_items i WHERE i.run_id = w.id)
           ))
         )
         ON CONFLICT(kind, scope, slot) DO UPDATE SET
           status = 'queued', attempt = 0, error_code = NULL,
           scheduled_at = excluded.scheduled_at, next_attempt_at = excluded.next_attempt_at
         WHERE jobs.status = 'succeeded'
           AND (jobs.kind = 'weekly_releases'
                OR (jobs.kind = 'daily_mix' AND jobs.scheduled_at <= ?3-900000))",
    )
    .bind(&slots.daily)
    .bind(&slots.weekly)
    .bind(now)
    .bind(&slots.thematic)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

pub(super) async fn process(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease = queue::owns_lease(&mut transaction, job, now).await?;
    if !owns_lease {
        return transaction.commit().await;
    }

    let slots = current_slots(&mut transaction, now).await?;
    if job.kind == "radio_seeds" {
        // Семена радио живут дневным слотом, как daily_mix: пропущенный слот
        // не выполняется задним числом (docs/SCHEDULER.md).
        if slots.daily != job.slot {
            queue::supersede(&mut transaction, job).await?;
            return transaction.commit().await;
        }
        crate::recommendations::refresh_radio_seeds(&mut transaction, &job.scope, now)
            .await
            .map_err(|_| sqlx::Error::Protocol("Radio seeds refresh failed".into()))?;
        queue::complete(&mut transaction, job, now).await?;
        return transaction.commit().await;
    }

    let kind: CollectionKind = job
        .kind
        .parse()
        .map_err(|_| sqlx::Error::Protocol("Unknown snapshot kind".into()))?;
    let current = match kind {
        CollectionKind::WeeklyReleases => slots.weekly,
        CollectionKind::Thematic => slots.thematic,
        _ => slots.daily,
    };
    if current != job.slot {
        // Пропущенный слот не публикуется задним числом (docs/SCHEDULER.md).
        queue::supersede(&mut transaction, job).await?;
        return transaction.commit().await;
    }

    let account = ActiveAccount {
        user_id: job.scope.clone(),
        device_id: Uuid::nil().to_string(),
        role: "user".to_owned(),
    };
    crate::recommendations::ensure_runs(&mut transaction, &account, Some(kind), now)
        .await
        .map_err(|_| sqlx::Error::Protocol("Snapshot publish failed".into()))?;
    queue::complete(&mut transaction, job, now).await?;
    transaction.commit().await
}
