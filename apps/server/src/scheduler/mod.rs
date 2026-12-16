//! Independent server workers; SQLite owns durable jobs, leases and publication.

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::{auth::now_ms, catalog::Catalog, config::ServerConfig};

mod aggregate;
#[cfg(test)]
mod analyzer;
mod backup;
pub(crate) mod embedding;
mod maintenance;
mod queue;
mod recommendations;
mod runtime;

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

async fn poll_snapshots(
    database: &SqlitePool,
    started_at: i64,
    prepare_catalog: impl AsyncFnOnce(i64),
) -> Result<(), sqlx::Error> {
    poll_snapshots_at(database, started_at, prepare_catalog, clock).await
}

async fn poll_snapshots_at(
    database: &SqlitePool,
    started_at: i64,
    prepare_catalog: impl AsyncFnOnce(i64),
    read_clock: impl Fn() -> Result<i64, sqlx::Error>,
) -> Result<(), sqlx::Error> {
    let now = read_clock()?;
    let prepared_slot = daily_slot(database, now).await?;
    // Preparation uses its own persisted daily reservation and network budget.
    // Neither it nor the aggregate pass can be overtaken by snapshot publication.
    prepare_catalog(now).await;
    aggregate::enqueue(database, clock()?).await?;
    // Агрегаты пересчитываются до снимков рекомендаций: планировщик обещает
    // сверку «перед дневной генерацией» (docs/SCHEDULER.md).
    for _ in 0..2 {
        let Some(job) =
            queue::claim_global(database, clock()?, aggregate::AGGREGATE_JOB_KIND).await?
        else {
            break;
        };
        if aggregate::process(database, &job).await.is_err() {
            queue::retry(database, &job, clock()?, aggregate::AGGREGATE_ERROR).await?;
        }
    }
    let now = read_clock()?;
    if daily_slot(database, now).await? != prepared_slot {
        // A slow preparation or aggregate batch can cross 05:00. Let the
        // next tick prepare the new slot before enqueuing its snapshots.
        return Ok(());
    }
    recommendations::enqueue(database, now, started_at).await?;
    for _ in 0..4 {
        let Some(job) = queue::claim(database, clock()?).await? else {
            break;
        };
        if recommendations::process(database, &job).await.is_err() {
            queue::retry(database, &job, clock()?, queue::SNAPSHOT_ERROR).await?;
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
