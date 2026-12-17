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
