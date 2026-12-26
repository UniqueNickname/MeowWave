//! Independent server workers; SQLite owns durable jobs, leases and publication.

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::{auth::now_ms, catalog::Catalog, config::ServerConfig};

mod aggregate;
#[cfg(test)]
mod analyzer;
mod backup;
pub(crate) mod calendar;
pub(crate) mod embedding;
mod maintenance;
mod preparation;
mod process_usage;
mod queue;
mod radio;
mod recommendations;
mod runtime;
mod snapshot_schedule;

pub(crate) use backup::BACKUP_JOB_KIND;
pub use runtime::Scheduler;

pub(crate) const RESTORE_JOB_KIND: &str = "db_restore";

pub async fn run_snapshot_jobs(database: SqlitePool, config: ServerConfig) {
    runtime::run_snapshot_jobs(database, config).await;
}

pub(crate) fn start(
    database: SqlitePool,
    config: ServerConfig,
    catalog: Arc<Catalog>,
) -> Scheduler {
    runtime::start(database, config, catalog)
}

fn clock() -> Result<i64, sqlx::Error> {
    now_ms().ok_or_else(|| sqlx::Error::Protocol("Clock is out of range".into()))
}

#[cfg(test)]
async fn poll_snapshots(
    database: &SqlitePool,
    started_at: i64,
    prepare_catalog: impl AsyncFnOnce(i64),
) -> Result<(), sqlx::Error> {
    poll_snapshots_at(database, started_at, prepare_catalog, clock, false).await
}

async fn poll_snapshots_at(
    database: &SqlitePool,
    started_at: i64,
    prepare_catalog: impl AsyncFnOnce(i64),
    read_clock: impl Fn() -> Result<i64, sqlx::Error>,
    prepare_profiles: bool,
) -> Result<(), sqlx::Error> {
    let now = read_clock()?;
    let prepared_slot = daily_slot(database, now).await?;
    // Preparation uses its own persisted daily reservation and network budget.
    // Neither it nor the aggregate pass can be overtaken by snapshot publication.
    prepare_catalog(now).await;
    reconcile_aggregates(database, &read_clock).await?;
    let now = read_clock()?;
    if daily_slot(database, now).await? != prepared_slot {
        return Ok(());
    }
    let external_in_flight: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_catalog_daily
          WHERE slot=?1 AND finished_at IS NULL AND started_at>?2-90000)",
    )
    .bind(&prepared_slot)
    .bind(now)
    .fetch_one(database)
    .await?;
    if external_in_flight {
        return Ok(());
    }
    let dirty: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM listening_dirty_days)")
        .fetch_one(database)
        .await?;
    if dirty {
        return Ok(());
    }
    let readiness = preparation::ready(database, now, prepare_profiles, &read_clock).await?;
    if readiness == preparation::Readiness::Waiting {
        return Ok(());
    }
    let now = read_clock()?;
    if daily_slot(database, now).await? != prepared_slot {
        return Ok(());
    }
    recommendations::enqueue(database, now, started_at).await?;
    snapshot_schedule::dispatch(database, read_clock, prepare_profiles).await?;
    if prepare_profiles && readiness == preparation::Readiness::Ready {
        // Process debounced changes even when today's preparation is already
        // complete. This still runs on the same lane, never alongside a snapshot.
        crate::sync::poll_taste_refresh(database).await?;
    }
    Ok(())
}

async fn reconcile_aggregates(
    database: &SqlitePool,
    now: &impl Fn() -> Result<i64, sqlx::Error>,
) -> Result<(), sqlx::Error> {
    for _ in 0..2 {
        aggregate::enqueue(database, now()?).await?;
        let Some(job) =
            queue::claim_global(database, now()?, aggregate::AGGREGATE_JOB_KIND).await?
        else {
            break;
        };
        if aggregate::process(database, &job).await.is_err() {
            queue::retry(database, &job, now()?, aggregate::AGGREGATE_ERROR).await?;
        }
    }
    Ok(())
}

async fn daily_slot(database: &SqlitePool, now: i64) -> Result<String, sqlx::Error> {
    let mut connection = database.acquire().await?;
    Ok(crate::recommendations::current_slots(&mut connection, now)
        .await?
        .daily)
}

async fn poll_backups(database: &SqlitePool) -> Result<(), sqlx::Error> {
    for _ in 0..2 {
        let Some(job) = queue::claim_global(database, clock()?, BACKUP_JOB_KIND).await? else {
            break;
        };
        if backup::process(database, &job).await.is_err() {
            let now = clock()?;
            if job.attempt >= backup::MAX_ATTEMPTS {
                backup::fail(database, &job, now).await?;
            } else {
                queue::retry(database, &job, now, backup::BACKUP_ERROR).await?;
            }
        }
    }
    Ok(())
}

async fn poll_embeddings(database: &SqlitePool, config: &ServerConfig) -> Result<(), sqlx::Error> {
    embedding::enqueue(database, config, clock()?).await?;
    // Only reconcile real cached results. Authorized Windows clients claim jobs
    // requiring inference and publish under the existing fence.
    embedding::reconcile_cached(database, clock()?).await
}

#[cfg(test)]
async fn poll(database: &SqlitePool, config: &ServerConfig) -> Result<(), sqlx::Error> {
    poll_since(database, config, clock()?).await
}

// Drive each production poll body once without a timer in database tests.
#[cfg(test)]
async fn poll_since(
    database: &SqlitePool,
    config: &ServerConfig,
    started_at: i64,
) -> Result<(), sqlx::Error> {
    poll_snapshots(database, started_at, async |_| {}).await?;
    poll_backups(database).await?;
    poll_embeddings(database, config).await?;
    maintenance::poll(database, clock()?).await
}

#[cfg(test)]
mod tests;
