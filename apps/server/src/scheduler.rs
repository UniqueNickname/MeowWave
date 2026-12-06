// Фоновый исполнитель снимков рекомендаций (docs/SCHEDULER.md): poller подбирает
// из jobs задачи daily_mix, weekly_releases и thematic, публикует снимки
// текущего слота ленивой публикацией recommendations и ведёт lease/fence/backoff.
// Задачи устаревших слотов закрываются как superseded; публикация снимков
// радио-заставок и агрегатов слушания появится вместе с их конвейерами.

use std::time::Duration;

use sqlx::SqlitePool;
use tokio::time::{self, MissedTickBehavior};
use uuid::Uuid;

use crate::auth::now_ms;
use crate::auth::ActiveAccount;
use crate::recommendations::{self, daily_slot, slot_hour_ms, weekly_slot, CollectionKind};

const POLL: Duration = Duration::from_secs(15);
const LEASE_MS: i64 = 90_000;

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
    for _ in 0..4 {
        let Some(job) = claim(database, clock()?).await? else {
            break;
        };
        if process(database, &job).await.is_err() {
            retry(database, &job, clock()?).await?;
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
           WHERE j.kind IN ('daily_mix', 'weekly_releases', 'thematic') AND u.status = 'active'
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

async fn retry(database: &SqlitePool, job: &Claimed, now: i64) -> Result<(), sqlx::Error> {
    let delay = match job.attempt {
        1 => 60_000,
        2 => 300_000,
        3 => 900_000,
        _ => 3_600_000,
    };
    sqlx::query(
        "UPDATE jobs SET status = 'retry', lease_until = NULL, error_code = 'SNAPSHOT_PUBLISH_FAILED',
           next_attempt_at = ?4 + abs(random() % (?5 / 10 + 1))
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .bind(now + delay)
    .bind(delay)
    .execute(database)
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
}
