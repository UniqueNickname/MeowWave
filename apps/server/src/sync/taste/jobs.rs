use std::time::Duration;

use super::*;
use tokio::time::{self, MissedTickBehavior};

const POLL: Duration = Duration::from_secs(15);
const LEASE_MS: i64 = 90_000;
const DEBOUNCE_MS: i64 = 30_000;

#[derive(sqlx::FromRow)]
struct Job {
    id: String,
    scope: String,
    fence: i64,
    attempt: i64,
}

pub async fn run_taste_refresh(database: SqlitePool) {
    let mut ticks = time::interval(POLL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        if poll(&database).await.is_err() {
            eprintln!("Could not process the taste refresh queue");
        }
    }
}

fn clock() -> Result<i64, sqlx::Error> {
    now_ms().ok_or_else(|| sqlx::Error::Protocol("Clock is out of range".into()))
}

pub(crate) async fn poll(database: &SqlitePool) -> Result<(), sqlx::Error> {
    enqueue(database, clock()?).await?;
    for _ in 0..8 {
        let Some(job) = claim(database, clock()?).await? else {
            break;
        };
        if refresh_job(database, &job).await.is_err() {
            retry(database, &job, clock()?).await?;
        }
    }
    Ok(())
}

async fn enqueue(database: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         SELECT lower(hex(randomblob(16))), 'taste_refresh', u.id, 'current', 'queued', ?1, ?2
         FROM users u
         LEFT JOIN taste_profiles p ON p.user_id = u.id
         LEFT JOIN listening_stats_revisions l ON l.user_id = u.id
         LEFT JOIN taste_like_revisions t ON t.user_id = u.id
         CROSS JOIN listening_credit_revision c
         WHERE u.status = 'active' AND c.singleton = 1
           AND (p.user_id IS NOT NULL OR l.user_id IS NOT NULL OR t.user_id IS NOT NULL)
           AND (p.user_id IS NULL OR p.config_version <> ?3 OR p.updated_at > ?1
                OR p.valid_until <= ?1 OR p.credit_revision <> c.revision
                OR p.source_watermark <> coalesce(l.revision, 0) + coalesce(t.revision, 0))
         ON CONFLICT(kind, scope, slot) DO UPDATE SET
           status = 'queued', scheduled_at = excluded.scheduled_at,
           next_attempt_at = excluded.next_attempt_at, attempt = 0, error_code = NULL
         WHERE jobs.status IN ('succeeded', 'superseded')",
    )
    .bind(now)
    .bind(now + DEBOUNCE_MS)
    .bind(CONFIG_VERSION)
    .execute(database)
    .await?;
    Ok(())
}

async fn claim(database: &SqlitePool, now: i64) -> Result<Option<Job>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE jobs SET status = 'running', fence = fence + 1, attempt = attempt + 1,
           last_started_at = ?1, lease_until = ?2
         WHERE id = (
           SELECT j.id FROM jobs j JOIN users u ON u.id = j.scope
           WHERE j.kind = 'taste_refresh' AND u.status = 'active'
             AND ((j.status IN ('queued', 'retry') AND j.next_attempt_at <= ?1)
                  OR (j.status = 'running' AND j.lease_until <= ?1))
           ORDER BY j.next_attempt_at, j.id LIMIT 1
         )
         RETURNING id, scope, fence, attempt",
    )
    .bind(now)
    .bind(now + LEASE_MS)
    .fetch_optional(database)
    .await
}

async fn refresh_job(database: &SqlitePool, job: &Job) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin().await?;
    let calculated_at = clock()?;
    let sources = read_sources(&mut transaction, &job.scope).await?;
    let valid_until = valid_until(&mut transaction, &job.scope, calculated_at).await?;
    let inputs = if fresh_snapshot(&mut transaction, &job.scope, calculated_at, &sources)
        .await?
        .is_none()
    {
        Some(read_inputs(&mut transaction, &job.scope, calculated_at).await?)
    } else {
        None
    };

    transaction.commit().await?;
    let profile = if let Some(inputs) = inputs {
        let mut calculation = tokio::task::spawn_blocking(move || inputs.build(calculated_at));
        let mut heartbeat = time::interval_at(time::Instant::now() + POLL, POLL);
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                result = &mut calculation => {
                    let mut profile = result.map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
                    let mut transaction = database.begin().await?;
                    clusters::refresh(&mut transaction, &job.scope, &mut profile).await?;
                    transaction.commit().await?;
                    break Some(profile);
                }
                _ = heartbeat.tick() => {
                    if !renew(database, job).await? {
                        // Keep the worker's CPU concurrency bounded even after losing its lease.
                        let _ = calculation.await;
                        return Ok(());
                    }
                }
            }
        }
    } else {
        None
    };
    publish(database, job, calculated_at, &sources, valid_until, profile).await
}

async fn renew(database: &SqlitePool, job: &Job) -> Result<bool, sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let result = sqlx::query(
        "UPDATE jobs SET lease_until = ?4
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .bind(now + LEASE_MS)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(result.rows_affected() == 1)
}

async fn publish(
    database: &SqlitePool,
    job: &Job,
    calculated_at: i64,
    sources: &Sources,
    valid_until: i64,
    profile: Option<Horizons>,
) -> Result<(), sqlx::Error> {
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

    let active: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND status = 'active')")
            .bind(&job.scope)
            .fetch_one(&mut *transaction)
            .await?;
    let status = if !active {
        "superseded"
    } else {
        let current = read_sources(&mut transaction, &job.scope).await?;
        if fresh_snapshot(&mut transaction, &job.scope, now, &current)
            .await?
            .is_some()
        {
            "succeeded"
        } else if let Some(profile) =
            profile.filter(|_| *sources == current && (calculated_at..valid_until).contains(&now))
        {
            save_snapshot(
                &mut transaction,
                &job.scope,
                sources,
                calculated_at,
                valid_until,
                profile,
            )
            .await?;
            "succeeded"
        } else {
            "queued"
        }
    };
    sqlx::query(
        "UPDATE jobs SET status = ?2, lease_until = NULL, error_code = NULL, attempt = 0,
           succeeded_at = CASE WHEN ?2 = 'succeeded' THEN ?3 ELSE succeeded_at END,
           scheduled_at = CASE WHEN ?2 = 'queued' THEN ?3 ELSE scheduled_at END,
           next_attempt_at = ?4
         WHERE id = ?1",
    )
    .bind(&job.id)
    .bind(status)
    .bind(now)
    .bind(now + DEBOUNCE_MS)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}

async fn retry(database: &SqlitePool, job: &Job, now: i64) -> Result<(), sqlx::Error> {
    let delay = match job.attempt {
        1 => 60_000,
        2 => 300_000,
        3 => 900_000,
        _ => 3_600_000,
    };
    sqlx::query(
        "UPDATE jobs SET status = 'retry', lease_until = NULL, error_code = 'TASTE_REFRESH_FAILED',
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
        sqlx::query("INSERT INTO taste_like_revisions VALUES (?, 1)")
            .bind(id)
            .execute(database)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn refresh_coalesces_changes_and_recovers_independently_after_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("jobs.sqlite");
        let database = crate::open_database(&path).await.unwrap();
        add_user(&database, "good").await;
        add_user(&database, "bad").await;
        sqlx::query(
            "CREATE TRIGGER reject_bad BEFORE INSERT ON taste_profiles WHEN NEW.user_id = 'bad'
             BEGIN SELECT RAISE(ABORT, 'test failure'); END",
        )
        .execute(&database)
        .await
        .unwrap();
        let now = clock().unwrap();
        let start = now - DEBOUNCE_MS;
        enqueue(&database, start).await.unwrap();
        sqlx::query("UPDATE taste_like_revisions SET revision = 2 WHERE user_id = 'good'")
            .execute(&database)
            .await
            .unwrap();
        enqueue(&database, start + 1).await.unwrap();
        assert!(claim(&database, now - 1).await.unwrap().is_none());
        poll(&database).await.unwrap();

        let jobs: Vec<(String, String, i64, i64)> = sqlx::query_as(
            "SELECT scope, status, attempt, next_attempt_at FROM jobs ORDER BY scope",
        )
        .fetch_all(&database)
        .await
        .unwrap();
        assert_eq!((&*jobs[0].0, &*jobs[0].1, jobs[0].2), ("bad", "retry", 1));
        assert_eq!((&*jobs[1].0, &*jobs[1].1), ("good", "succeeded"));
        let snapshots: Vec<(String, i64, i64)> =
            sqlx::query_as("SELECT user_id, version, source_watermark FROM taste_profiles")
                .fetch_all(&database)
                .await
                .unwrap();
        assert_eq!(snapshots, [("good".into(), 1, 2)]);
        assert!(jobs[0].3 >= now + 60_000);
        assert!(jobs[0].3 <= clock().unwrap() + 66_000);
        database.close().await;

        let database = crate::open_database(&path).await.unwrap();
        assert!(claim(&database, jobs[0].3 - 1).await.unwrap().is_none());
        sqlx::query("DROP TRIGGER reject_bad")
            .execute(&database)
            .await
            .unwrap();
        sqlx::query("UPDATE taste_profiles SET updated_at = ?1 - 1, valid_until = ?1")
            .bind(start)
            .execute(&database)
            .await
            .unwrap();
        enqueue(&database, start).await.unwrap();
        let job = claim(&database, now).await.unwrap().unwrap();
        assert_eq!(job.scope, "good");
        refresh_job(&database, &job).await.unwrap();
        let retry = claim(&database, jobs[0].3).await.unwrap().unwrap();
        assert_eq!((&*retry.scope, retry.attempt, retry.fence), ("bad", 2, 2));
        refresh_job(&database, &retry).await.unwrap();

        let versions: Vec<(String, i64)> =
            sqlx::query_as("SELECT user_id, version FROM taste_profiles ORDER BY user_id")
                .fetch_all(&database)
                .await
                .unwrap();
        assert_eq!(versions, [("bad".into(), 1), ("good".into(), 2)]);
    }

    #[tokio::test]
    async fn refresh_rejects_lost_lease_and_changed_inputs() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("jobs.sqlite"))
            .await
            .unwrap();
        add_user(&database, "owner").await;
        let now = clock().unwrap();
        enqueue(&database, now - LEASE_MS - DEBOUNCE_MS)
            .await
            .unwrap();
        let old = claim(&database, now - LEASE_MS).await.unwrap().unwrap();
        let current = claim(&database, now).await.unwrap().unwrap();
        assert!(!renew(&database, &old).await.unwrap());
        assert!(renew(&database, &current).await.unwrap());
        let old_sources = Sources {
            watermark: 1,
            credits: 0,
        };
        refresh_job(&database, &old).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT status FROM jobs")
                .fetch_one(&database)
                .await
                .unwrap(),
            "running"
        );
        sqlx::query("UPDATE taste_like_revisions SET revision = 2")
            .execute(&database)
            .await
            .unwrap();
        let horizon = || Horizon {
            recordings: vec![],
            artists: vec![],
        };
        let profile = Horizons {
            models: Vec::new(),
            short: horizon(),
            long: horizon(),
        };
        publish(
            &database,
            &current,
            now,
            &old_sources,
            now + LEASE_MS,
            Some(profile),
        )
        .await
        .unwrap();
        assert_eq!(
            sqlx::query_as::<_, (String, i64)>("SELECT status, fence FROM jobs")
                .fetch_one(&database)
                .await
                .unwrap(),
            ("queued".into(), current.fence)
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM taste_profiles")
                .fetch_one(&database)
                .await
                .unwrap(),
            0
        );
    }
}
