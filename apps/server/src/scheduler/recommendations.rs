// Исполнение задач снимков рекомендаций и семян радио (docs/SCHEDULER.md):
// обработчик подтверждает аренду, закрывает устаревший слот как superseded
// и публикует снимок текущего слота ленивой публикацией recommendations.

use sqlx::SqlitePool;
use uuid::Uuid;

use crate::auth::ActiveAccount;
use crate::recommendations::{current_slots, CollectionKind};

use super::{clock, queue, queue::Claimed};

pub(super) async fn enqueue(
    database: &SqlitePool,
    now: i64,
    started_at: i64,
) -> Result<(), sqlx::Error> {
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
         AND (r.kind NOT IN ('daily_mix','weekly_releases') OR NOT EXISTS (
             SELECT 1 FROM recommendation_runs w
             WHERE w.user_id=u.id AND w.kind=r.kind
               AND (w.slot>=r.slot OR (NOT ?5 AND w.published_at>=?6))
         ))
         ON CONFLICT(kind, scope, slot) DO NOTHING",
    )
    .bind(&slots.daily)
    .bind(&slots.weekly)
    .bind(now)
    .bind(&slots.thematic)
    .bind(slots.daily_started_at > started_at)
    .bind(started_at - 86_400_000)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

pub(super) async fn process(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    // Delay the writer lock until publication, not throughout vector retrieval.
    let mut transaction = database.begin().await?;
    let now = clock()?;
    let owns_lease = queue::owns_lease(&mut transaction, job, now).await?;
    if !owns_lease {
        return transaction.commit().await;
    }

    let active: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND status='active')")
            .bind(&job.scope)
            .fetch_one(&mut *transaction)
            .await?;
    if !active {
        queue::supersede(&mut transaction, job).await?;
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
        crate::recommendations::refresh_scheduled_radio_seeds(
            &mut transaction,
            &job.scope,
            &job.slot,
            job.generation_revision,
            now,
        )
        .await
        .map_err(|_| sqlx::Error::Protocol("Radio seeds refresh failed".into()))?;
        return complete_current(transaction, database, job).await;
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
    crate::recommendations::ensure_scheduled_runs(
        &mut transaction,
        &account,
        kind,
        now,
        job.generation_revision,
    )
    .await
    .map_err(|_| sqlx::Error::Protocol("Snapshot publish failed".into()))?;
    complete_current(transaction, database, job).await
}

async fn complete_current(
    mut transaction: sqlx::Transaction<'_, sqlx::Sqlite>,
    database: &SqlitePool,
    job: &Claimed,
) -> Result<(), sqlx::Error> {
    let completed_at = clock()?;
    if !queue::owns_lease(&mut transaction, job, completed_at).await? {
        return transaction.rollback().await;
    }
    let slots = current_slots(&mut transaction, completed_at).await?;
    let slot = match job.kind.as_str() {
        "weekly_releases" => slots.weekly,
        "thematic" => slots.thematic,
        _ => slots.daily,
    };
    if job.slot != slot {
        // Roll back prepared publication, then mark only the same live job
        // superseded. An administrator may already have replaced its fence.
        transaction.rollback().await?;
        let mut close = database.begin_with("BEGIN IMMEDIATE").await?;
        if queue::owns_lease(&mut close, job, clock()?).await? {
            queue::supersede(&mut close, job).await?;
        }
        return close.commit().await;
    }
    queue::complete(&mut transaction, job, completed_at).await?;
    transaction.commit().await
}
