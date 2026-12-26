// Механика очереди задач: сорванный публикацией снимок уходит в retry с кодом
// ошибки, backoff и исходным fence.

use crate::config::ServerConfig;
use crate::recommendations::current_slots;
use crate::scheduler::{clock, poll};

use super::fixtures::{add_job, add_user, job_status};

#[tokio::test]
async fn failed_publish_backs_off_and_keeps_the_fence() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_user(&database, "alice").await;
    sqlx::query(
        "CREATE TRIGGER reject_runs BEFORE INSERT ON recommendation_runs
         BEGIN SELECT RAISE(ABORT, 'test failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    let now = clock().unwrap();
    let slots = {
        let mut connection = database.acquire().await.unwrap();
        current_slots(&mut connection, now).await.unwrap()
    };
    add_job(&database, "daily_mix", "alice", &slots.daily).await;
    let config = ServerConfig::from_env().unwrap();
    let before_poll = clock().unwrap();
    poll(&database, &config).await.unwrap();
    let after_poll = clock().unwrap();

    let (status, error_code): (String, Option<String>) = job_status(&database, "daily_mix").await;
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
    let next: i64 = sqlx::query_scalar("SELECT next_attempt_at FROM jobs WHERE kind = 'daily_mix'")
        .fetch_one(&database)
        .await
        .unwrap();
    assert!((before_poll + 60_000..=after_poll + 66_000).contains(&next));
}

#[tokio::test]
async fn concurrent_claim_and_restart_leave_a_single_live_fence() {
    use crate::scheduler::{queue, BACKUP_JOB_KIND};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("scheduler.sqlite");
    let database = crate::open_database(&path).await.unwrap();
    let now = clock().unwrap();
    add_job(&database, BACKUP_JOB_KIND, "global", "snapshot").await;
    let (left, right) = tokio::join!(
        queue::claim_global(&database, now, BACKUP_JOB_KIND),
        queue::claim_global(&database, now, BACKUP_JOB_KIND),
    );
    let (left, right) = (left.unwrap(), right.unwrap());
    let first = match (left, right) {
        (Some(job), None) | (None, Some(job)) => job,
        _ => panic!("exactly one worker must acquire the job"),
    };
    database.close().await;

    let restarted = crate::open_database(&path).await.unwrap();
    let deadline = now + 90_000;
    assert!(
        queue::claim_global(&restarted, deadline - 1, BACKUP_JOB_KIND)
            .await
            .unwrap()
            .is_none()
    );
    let second = queue::claim_global(&restarted, deadline, BACKUP_JOB_KIND)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(second.fence, first.fence + 1);
    assert_eq!(second.attempt, first.attempt + 1);
    let mut transaction = restarted.begin().await.unwrap();
    assert!(!queue::owns_lease(&mut transaction, &first, deadline)
        .await
        .unwrap());
    assert!(queue::owns_lease(&mut transaction, &second, deadline)
        .await
        .unwrap());
}

#[tokio::test]
async fn one_active_lease_manual_priority_and_aged_automatic_work() {
    use crate::scheduler::queue;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("budget.sqlite");
    let db = crate::open_database(&path).await.unwrap();
    add_user(&db, "alice").await;
    for kind in [
        "daily_mix",
        "weekly_releases",
        "thematic",
        "radio_recording",
        "radio_artist",
    ] {
        add_job(&db, kind, "alice", "test").await;
    }
    sqlx::query("UPDATE jobs SET next_attempt_at=0,manual_priority=(kind<>'daily_mix')")
        .execute(&db)
        .await
        .unwrap();
    let (a, b) = tokio::join!(queue::claim(&db, 100), queue::claim(&db, 100));
    let claims = [a.unwrap(), b.unwrap()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(claims.len(), 1);
    assert!(claims[0].manual_priority);
    let first_id = claims[0].id.clone();
    db.close().await;

    let db = crate::open_database(&path).await.unwrap();
    assert!(queue::claim(&db, 90_099).await.unwrap().is_none());
    let restarted = queue::claim(&db, 90_100).await.unwrap().unwrap();
    assert_eq!(restarted.id, first_id);
    assert_eq!(restarted.fence, 2);
    let mut tx = db.begin().await.unwrap();
    assert!(!queue::owns_lease(&mut tx, &claims[0], 90_100)
        .await
        .unwrap());
    sqlx::query("UPDATE recommendation_dispatch SET pause_ms=7000")
        .execute(&mut *tx)
        .await
        .unwrap();
    queue::complete(&mut tx, &restarted, 90_101).await.unwrap();
    tx.commit().await.unwrap();
    assert!(queue::claim(&db, 97_100).await.unwrap().is_none());
    let manual = queue::claim(&db, 97_101).await.unwrap().unwrap();
    assert!(manual.manual_priority);
    let mut tx = db.begin().await.unwrap();
    queue::complete(&mut tx, &manual, 97_102).await.unwrap();
    tx.commit().await.unwrap();
    let automatic = queue::claim(&db, 104_102).await.unwrap().unwrap();
    assert_eq!(automatic.kind, "daily_mix");
}

#[tokio::test]
async fn completion_atomically_requeues_the_pending_generation_without_losing_the_fence() {
    use crate::scheduler::queue;
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("rerun.sqlite"))
        .await
        .unwrap();
    add_user(&db, "alice").await;
    add_job(&db, "daily_mix", "alice", "today").await;
    let job = queue::claim(&db, 100).await.unwrap().unwrap();
    sqlx::query("UPDATE jobs SET pending_rerun=1 WHERE id=?")
        .bind(&job.id)
        .execute(&db)
        .await
        .unwrap();
    let mut tx = db.begin().await.unwrap();
    assert!(queue::owns_lease(&mut tx, &job, 101).await.unwrap());
    queue::complete(&mut tx, &job, 101).await.unwrap();
    tx.commit().await.unwrap();
    let pending = queue::claim(&db, 101).await.unwrap().unwrap();
    assert_eq!(pending.id, job.id);
    assert_eq!(pending.generation_revision, job.generation_revision + 1);
    assert_eq!(pending.fence, job.fence + 1);
    assert!(pending.manual_priority);
}

#[tokio::test]
async fn opt_in_two_does_not_duplicate_a_scope_or_allow_a_third_lease() {
    use crate::scheduler::queue;
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("budget2.sqlite"))
        .await
        .unwrap();
    for user in ["a", "b", "c"] {
        add_user(&db, user).await;
        add_job(&db, "daily_mix", user, "today").await;
    }
    sqlx::raw_sql(
        "UPDATE recommendation_dispatch SET max_concurrent=2;
         UPDATE jobs SET next_attempt_at=1;",
    )
    .execute(&db)
    .await
    .unwrap();
    add_job(&db, "daily_mix", "a", "yesterday").await;
    let first = queue::claim(&db, 100).await.unwrap().unwrap();
    assert_eq!(first.scope, "a");
    let second = queue::claim(&db, 100).await.unwrap().unwrap();
    assert_ne!(first.scope, second.scope);
    assert!(queue::claim(&db, 100).await.unwrap().is_none());
}

#[tokio::test]
async fn weekly_claim_waits_for_matching_manual_generation_preparation() {
    use crate::scheduler::queue;
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("weekly-claim.sqlite"))
        .await
        .unwrap();
    add_user(&db, "alice").await;
    add_job(&db, "weekly_releases", "alice", "2026-12-26").await;
    let id: String = sqlx::query_scalar("SELECT id FROM jobs WHERE kind='weekly_releases'")
        .fetch_one(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE jobs SET manual_priority=1,generation_revision=2,next_attempt_at=1")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO recommendation_weekly_preparation(slot,request_key,started_at,finished_at)
         VALUES('2026-12-26','automatic',1,2),('2026-12-26',?,1,2)",
    )
    .bind(format!("manual/{id}/1"))
    .execute(&db)
    .await
    .unwrap();
    // Neither an automatic pass nor the preceding manual pass covers this job.
    assert!(queue::claim_prepared(&db, 100, true)
        .await
        .unwrap()
        .is_none());
    sqlx::query(
        "INSERT INTO recommendation_weekly_preparation(slot,request_key,started_at)
         VALUES('2026-12-26',?,100)",
    )
    .bind(format!("manual/{id}/2"))
    .execute(&db)
    .await
    .unwrap();
    assert!(queue::claim_prepared(&db, 101, true)
        .await
        .unwrap()
        .is_none());
    // An abandoned reservation falls back to the available catalog after its
    // external budget, so a failed provider cannot stall the scheduler forever.
    let job = queue::claim_prepared(&db, 90_100, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.id, id);
    assert_eq!(job.generation_revision, 2);
}
