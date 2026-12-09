// Механика очереди задач: сорванный публикацией снимок уходит в retry с кодом
// ошибки, backoff и исходным fence.

use crate::config::ServerConfig;
use crate::recommendations::{daily_slot, slot_hour_ms};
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
    let hour_ms = {
        let mut connection = database.acquire().await.unwrap();
        slot_hour_ms(&mut connection).await.unwrap()
    };
    add_job(&database, "daily_mix", "alice", &daily_slot(now, hour_ms)).await;
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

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
    assert!((clock().unwrap() + 60_000..=clock().unwrap() + 66_000).contains(&next));
}
