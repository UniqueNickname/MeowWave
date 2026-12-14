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

use std::time::Duration;

use sqlx::SqlitePool;
use tokio::time::{self, MissedTickBehavior};

use crate::auth::now_ms;

mod aggregate;
#[cfg(test)]
mod analyzer;
mod backup;
pub(crate) mod embedding;
mod maintenance;
mod queue;
mod recommendations;

pub(crate) use backup::BACKUP_JOB_KIND;

pub(crate) const RESTORE_JOB_KIND: &str = "db_restore";

const POLL: Duration = Duration::from_secs(15);

pub async fn run_snapshot_jobs(database: SqlitePool, config: crate::config::ServerConfig) {
    run_snapshot_loop(&database, &config, None).await;
}

pub(crate) async fn run_with_catalog(
    database: SqlitePool,
    config: crate::config::ServerConfig,
    catalog: std::sync::Arc<crate::catalog::Catalog>,
) {
    run_snapshot_loop(&database, &config, Some(&catalog)).await;
}

async fn run_snapshot_loop(
    database: &SqlitePool,
    config: &crate::config::ServerConfig,
    catalog: Option<&crate::catalog::Catalog>,
) {
    let started_at = match clock() {
        Ok(now) => now,
        Err(_) => {
            eprintln!("Could not start snapshot jobs: invalid clock");
            return;
        }
    };
    let mut ticks = time::interval(POLL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        if let Some(catalog) = catalog {
            if crate::catalog::daily_discovery::prepare(catalog)
                .await
                .is_err()
            {
                eprintln!("Daily catalog preparation failed; using cached data");
            }
        }
        if poll_since(database, config, started_at).await.is_err() {
            eprintln!("Could not process the snapshot jobs queue");
        }
    }
}

fn clock() -> Result<i64, sqlx::Error> {
    now_ms().ok_or_else(|| sqlx::Error::Protocol("Clock is out of range".into()))
}

#[cfg(test)]
async fn poll(
    database: &SqlitePool,
    config: &crate::config::ServerConfig,
) -> Result<(), sqlx::Error> {
    poll_since(database, config, clock()?).await
}

async fn poll_since(
    database: &SqlitePool,
    config: &crate::config::ServerConfig,
    started_at: i64,
) -> Result<(), sqlx::Error> {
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
    recommendations::enqueue(database, clock()?, started_at).await?;
    for _ in 0..4 {
        let Some(job) = queue::claim(database, clock()?).await? else {
            break;
        };
        if recommendations::process(database, &job).await.is_err() {
            queue::retry(database, &job, clock()?, queue::SNAPSHOT_ERROR).await?;
        }
    }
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
    // Воркер анализа эмбеддингов (docs/SCHEDULER.md, ADR-20): поллер ставит
    // задачи для записей без совместимого вектора при допущенной модели,
    // кеш-проверка перед получением аудио, анализ через AudioAnalyzer trait,
    // публикация вектора и закрытие задачи в ОДНОЙ транзакции с проверкой
    // fence/аренды. Лимиты из конфигурации сервера (единственный источник
    // размещенческих параметров — SERVER.md, строка 7). Аудио транзиентно:
    // живёт только на время анализа, физическое отбрасывается сразу после
    // публикации вектора (ADR-20).
    embedding::enqueue(database, config, clock()?).await?;
    // Until a real audio backend is configured, only reconcile cached results.
    // Missing vectors remain queued for an independent worker; never fabricate them.
    embedding::reconcile_cached(database, clock()?).await?;
    maintenance::poll(database, clock()?).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
