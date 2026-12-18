// Агрегаты слушания: поллер ставит задачу по меткам грязных суток и пересчитывает
// сутки заново из источников, не накапливая дублирующиеся строки очереди.

use crate::config::ServerConfig;
use crate::scheduler::aggregate::AGGREGATE_JOB_KIND;
use crate::scheduler::poll;

use super::fixtures::{add_listening_fixture, dirty_days, job_status, mark_day_dirty};

#[tokio::test]
async fn poll_recomputes_dirty_days_from_the_source_events() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_listening_fixture(&database).await;
    // Испорченный агрегат: завышенное время по rec-1 и лишняя строка по записи,
    // которой нет в источниках.
    sqlx::query(
        "INSERT INTO listening_daily
               (user_id, day, dimension, bucket, listened_ms, qualified, skips, full, repeats)
             VALUES ('bob', '2026-01-01', 'recording', 'rec-1', 90000, 4, 0, 0, 0),
                    ('bob', '2026-01-01', 'recording', 'rec-9', 1000, 1, 0, 0, 0)",
    )
    .execute(&database)
    .await
    .unwrap();
    mark_day_dirty(&database, "bob", "2026-01-01").await;

    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

    assert_eq!(
        job_status(&database, AGGREGATE_JOB_KIND).await.0,
        "succeeded"
    );
    // Пересчёт берёт время из интервалов с обрезкой по полночи, а счётчики —
    // из попыток по дню старта; строка без источника удалена.
    let rows: Vec<(String, i64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT bucket, listened_ms, qualified, skips, full, repeats
             FROM listening_daily WHERE user_id = 'bob' AND day = '2026-01-01' ORDER BY bucket",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            ("rec-1".to_owned(), 30_000, 1, 0, 0, 0),
            ("rec-2".to_owned(), 10_000, 1, 0, 1, 1),
        ]
    );
    assert!(dirty_days(&database).await.is_empty());
}

#[tokio::test]
async fn aggregate_queue_follows_the_dirty_day_marks() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_listening_fixture(&database).await;

    // Пока нет грязных суток, поллер не создаёт задачу агрегата.
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = ?1")
        .bind(AGGREGATE_JOB_KIND)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(jobs, 0);

    mark_day_dirty(&database, "bob", "2026-01-02").await;
    poll(&database, &config).await.unwrap();
    assert_eq!(
        job_status(&database, AGGREGATE_JOB_KIND).await.0,
        "succeeded"
    );
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT bucket, listened_ms FROM listening_daily
             WHERE user_id = 'bob' AND day = '2026-01-02' ORDER BY bucket",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(rows, [("rec-2".to_owned(), 20_000)]);

    // Новая метка переоткрывает ту же строку задачи вместо новой очереди,
    // а живую задачу постановка не трогает.
    mark_day_dirty(&database, "bob", "2026-01-02").await;
    poll(&database, &config).await.unwrap();
    let (count, status, attempt): (i64, String, i64) =
        sqlx::query_as("SELECT count(*), max(status), max(attempt) FROM jobs WHERE kind = ?1")
            .bind(AGGREGATE_JOB_KIND)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!((count, status.as_str(), attempt), (1, "succeeded", 1));
    assert!(dirty_days(&database).await.is_empty());
}

#[tokio::test]
async fn scheduled_publication_follows_catalog_preparation_and_aggregate_reconciliation() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("order.sqlite"))
        .await
        .unwrap();
    add_listening_fixture(&db).await;
    mark_day_dirty(&db, "bob", "2026-01-01").await;
    sqlx::query("CREATE TABLE test_catalog_ready (ready INTEGER NOT NULL)")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER test_check_dependencies BEFORE INSERT ON recommendation_runs
         WHEN NOT EXISTS (SELECT 1 FROM test_catalog_ready)
           OR EXISTS (SELECT 1 FROM listening_dirty_days)
         BEGIN SELECT RAISE(ABORT, 'snapshot overtook a dependency'); END",
    )
    .execute(&db)
    .await
    .unwrap();
    let now = crate::scheduler::clock().unwrap();
    crate::scheduler::poll_snapshots(&db, now, async |_| {
        sqlx::query("INSERT INTO test_catalog_ready VALUES (1)")
            .execute(&db)
            .await
            .unwrap();
    })
    .await
    .unwrap();
    assert!(dirty_days(&db).await.is_empty());
    // Five mechanisms can be due together, but the pass admits at most
    // four calculations. Drain once more without changing either dependency.
    crate::scheduler::poll_snapshots(&db, now, async |_| {})
        .await
        .unwrap();
    assert_eq!(job_status(&db, "daily_mix").await.0, "succeeded");
}
