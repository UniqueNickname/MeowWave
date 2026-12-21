use sqlx::{Connection, SqliteConnection};

async fn fixture() -> SqliteConnection {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE users(id TEXT PRIMARY KEY);
         INSERT INTO users VALUES('test-owner'),('other-owner');
         CREATE TABLE jobs(id TEXT PRIMARY KEY,kind TEXT,scope TEXT,status TEXT,fence INTEGER,
             generation_revision INTEGER,attempt INTEGER,scheduled_at INTEGER,enqueued_at INTEGER,
             last_started_at INTEGER,finished_at INTEGER,error_code TEXT);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../migrations/0116_recommendation_diagnostics.sql"
    ))
    .execute(&mut db)
    .await
    .unwrap();
    db
}

#[tokio::test]
async fn retries_preserve_original_fence_revision_and_timing() {
    let mut db = fixture().await;
    sqlx::raw_sql(
        "INSERT INTO jobs VALUES('job','daily_mix','test-owner','queued',0,2,0,120,125,NULL,NULL,NULL);
         UPDATE jobs SET status='running',fence=1,attempt=1,last_started_at=130;
         UPDATE jobs SET status='retry',finished_at=145,error_code='SNAPSHOT_PUBLISH_FAILED';
         UPDATE jobs SET status='running',fence=2,attempt=2,last_started_at=165,finished_at=NULL;
         UPDATE jobs SET status='succeeded',finished_at=175,error_code=NULL;",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let rows: Vec<(i64, i64, String, i64, i64)> = sqlx::query_as(
        "SELECT fence,revision,outcome,start_ms,finish_ms FROM recommendation_job_history ORDER BY fence",
    )
    .fetch_all(&mut db)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            (1, 2, "retry".into(), 130, 145),
            (2, 2, "succeeded".into(), 165, 175)
        ]
    );
}

#[tokio::test]
async fn bounded_history_drops_oldest_only_for_its_owner_and_follows_account_deletion() {
    let mut db = fixture().await;
    sqlx::raw_sql(
        "INSERT INTO jobs VALUES('other','radio_snapshots','other-owner','queued',0,1,0,0,NULL,NULL,NULL,NULL);
         UPDATE jobs SET status='running',fence=1,attempt=1,last_started_at=7;
         INSERT INTO jobs
           WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<205)
           SELECT CAST(i AS TEXT),'daily_mix','test-owner','queued',0,1,0,0,NULL,NULL,NULL,NULL FROM seq;
         UPDATE jobs SET status='running',fence=1,attempt=1,last_started_at=CAST(id AS INTEGER)
          WHERE scope='test-owner';
         UPDATE jobs SET status='succeeded',finished_at=300 WHERE scope='test-owner';",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT owner,count(*),min(start_ms) FROM recommendation_job_history GROUP BY owner ORDER BY owner",
    )
    .fetch_all(&mut db)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [("other-owner".into(), 1, 7), ("test-owner".into(), 200, 6)]
    );
    sqlx::query("DELETE FROM users WHERE id='test-owner'")
        .execute(&mut db)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM recommendation_job_history")
            .fetch_one(&mut db)
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn bounded_batch_continuation_is_not_reported_as_success_or_left_running() {
    let mut db = fixture().await;
    sqlx::raw_sql(
        "INSERT INTO jobs VALUES('job','radio_snapshots','test-owner','queued',0,4,0,120,125,NULL,NULL,NULL);
         UPDATE jobs SET status='running',fence=1,attempt=1,last_started_at=130;
         UPDATE jobs SET status='queued',attempt=0,finished_at=145;
         UPDATE jobs SET status='running',fence=2,attempt=1,last_started_at=165,finished_at=NULL;
         UPDATE jobs SET status='queued',generation_revision=5,attempt=0,finished_at=175;",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let phases: Vec<(String, i64)> =
        sqlx::query_as("SELECT outcome,finish_ms FROM recommendation_job_history ORDER BY fence")
            .fetch_all(&mut db)
            .await
            .unwrap();
    assert_eq!(
        phases,
        [("continued".into(), 145), ("succeeded".into(), 175)]
    );
}
