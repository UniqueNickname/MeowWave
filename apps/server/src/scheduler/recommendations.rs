// Исполнение задач снимков рекомендаций и семян радио (docs/SCHEDULER.md):
// обработчик подтверждает аренду, закрывает устаревший слот как superseded
// и публикует снимок текущего слота ленивой публикацией recommendations.

use sqlx::SqlitePool;
use uuid::Uuid;

use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::{current_slots, snapshot_retry::retry_snapshot, CollectionKind};

use super::{calendar::mechanism, queue, queue::Claimed, snapshot_schedule::legacy_radio_auto};

pub(super) use super::snapshot_schedule::enqueue;

#[cfg(test)]
pub(super) async fn process(database: &SqlitePool, job: &Claimed) -> Result<(), AuthFailure> {
    process_at(database, job, &super::clock).await
}

pub(super) async fn process_at(
    database: &SqlitePool,
    job: &Claimed,
    clock: &impl Fn() -> Result<i64, sqlx::Error>,
) -> Result<(), AuthFailure> {
    if job.kind == super::radio::KIND {
        return Ok(super::radio::process_at(database, job, clock).await?);
    }
    process_collection_at(database, job, clock, async || {}).await
}

pub(super) async fn process_collection_at(
    database: &SqlitePool,
    job: &Claimed,
    clock: &impl Fn() -> Result<i64, sqlx::Error>,
    before_generation: impl AsyncFn(),
) -> Result<(), AuthFailure> {
    retry_snapshot(|_| process_attempt(database, job, clock, &before_generation)).await
}

async fn process_attempt(
    database: &SqlitePool,
    job: &Claimed,
    clock: &impl Fn() -> Result<i64, sqlx::Error>,
    before_generation: &impl AsyncFn(),
) -> Result<(), AuthFailure> {
    // Delay the writer lock until publication, not throughout vector retrieval.
    let mut transaction = database.begin().await?;
    let now = clock()?;
    let owns_lease = queue::owns_lease(&mut transaction, job, now).await?;
    if !owns_lease {
        return Ok(transaction.commit().await?);
    }

    let active: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND status='active')")
            .bind(&job.scope)
            .fetch_one(&mut *transaction)
            .await?;
    if !active {
        queue::supersede(&mut transaction, job, now).await?;
        return Ok(transaction.commit().await?);
    }
    if !current(&mut transaction, job, now).await? {
        queue::supersede(&mut transaction, job, now).await?;
        return Ok(transaction.commit().await?);
    }
    before_generation().await;
    if let Some(mode) = match job.kind.as_str() {
        "radio_seeds" => Some(None),
        "radio_recording" => Some(Some("recording")),
        "radio_artist" => Some(Some("artist")),
        _ => None,
    } {
        crate::recommendations::refresh_scheduled_radio_seeds(
            &mut transaction,
            &job.scope,
            &job.slot,
            job.generation_revision,
            now,
            mode,
        )
        .await?;
        return Ok(complete_current(transaction, database, job, clock).await?);
    }
    let kind: CollectionKind = job
        .kind
        .parse()
        .map_err(|_| sqlx::Error::Protocol("Unknown snapshot kind".into()))?;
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
    .await?;
    Ok(complete_current(transaction, database, job, clock).await?)
}

async fn complete_current(
    mut transaction: sqlx::Transaction<'_, sqlx::Sqlite>,
    database: &SqlitePool,
    job: &Claimed,
    clock: &impl Fn() -> Result<i64, sqlx::Error>,
) -> Result<(), sqlx::Error> {
    let completed_at = clock()?;
    if !queue::owns_lease(&mut transaction, job, completed_at).await? {
        return transaction.rollback().await;
    }
    if !current(&mut transaction, job, completed_at).await? {
        // Roll back prepared publication, then mark only the same live job
        // superseded. An administrator may already have replaced its fence.
        transaction.rollback().await?;
        let mut close = database.begin_with("BEGIN IMMEDIATE").await?;
        let now = clock()?;
        if queue::owns_lease(&mut close, job, now).await? {
            queue::supersede(&mut close, job, now).await?;
        }
        return close.commit().await;
    }
    let produced = if job.manual_priority
        && matches!(
            job.kind.as_str(),
            "daily_mix" | "weekly_releases" | "thematic" | "acoustic" | "discovery" | "forgotten"
        ) {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM recommendation_runs WHERE user_id=? AND kind=?
                AND slot=? AND generation_revision=? AND state IN ('ready','partial'))",
        )
        .bind(&job.scope)
        .bind(&job.kind)
        .bind(&job.slot)
        .bind(job.generation_revision)
        .fetch_one(&mut *transaction)
        .await?
    } else {
        true
    };
    queue::complete(&mut transaction, job, completed_at).await?;
    if !produced {
        sqlx::query("UPDATE jobs SET status='failed',error_code='RECOMMENDATION_NO_NEW_SNAPSHOT',succeeded_at=NULL
                     WHERE id=? AND fence=? AND status='succeeded'")
            .bind(&job.id).bind(job.fence).execute(&mut *transaction).await?;
    }
    transaction.commit().await
}

async fn current(
    db: &mut sqlx::SqliteConnection,
    job: &Claimed,
    now: i64,
) -> Result<bool, sqlx::Error> {
    if job.kind == "radio_seeds" {
        return Ok(current_slots(&mut *db, now).await?.daily == job.slot
            && (job.manual_priority || legacy_radio_auto(db, now).await?));
    }
    let schedule = mechanism(db, &job.kind, now).await?;
    Ok((job.manual_priority
        || (schedule.enabled && schedule.slot.starts >= schedule.automatic_after))
        && job.slot == schedule.slot.date)
}
