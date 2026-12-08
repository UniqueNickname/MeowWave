// Снимки БД: проверенный файл снимка с digest и закрытие пары jobs/backups
// после исчерпания попыток.

use crate::config::ServerConfig;
use crate::scheduler::BACKUP_JOB_KIND;
use crate::scheduler::{backup, clock, poll, queue};

use super::fixtures::{add_job, job_status};

#[tokio::test]
async fn poll_creates_a_verified_backup_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    let backup_id = "11111111-1111-4111-8111-111111111111";
    let schema_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&database)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO backups (id, created_at, state, schema_version, filename)
             VALUES (?1, 0, 'queued', ?2, ?3)",
    )
    .bind(backup_id)
    .bind(schema_version)
    .bind(format!("{backup_id}.sqlite"))
    .execute(&database)
    .await
    .unwrap();
    add_job(&database, BACKUP_JOB_KIND, "global", backup_id).await;
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

    assert_eq!(job_status(&database, BACKUP_JOB_KIND).await.0, "succeeded");
    let (state, size, sha256): (String, Option<i64>, Option<String>) =
        sqlx::query_as("SELECT state, size_bytes, sha256 FROM backups WHERE id = ?1")
            .bind(backup_id)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(state, "ready");
    assert!(size.unwrap() > 0);
    assert_eq!(sha256.unwrap().len(), 64);
    assert!(directory
        .path()
        .join("backups")
        .join(format!("{backup_id}.sqlite"))
        .exists());
}

#[tokio::test]
async fn exhausted_backup_attempts_close_job_and_row_together() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    let backup_id = "22222222-2222-4222-8222-222222222222";
    sqlx::query(
        "INSERT INTO backups (id, created_at, state, schema_version, filename)
             VALUES (?1, 0, 'queued', 1, ?2)",
    )
    .bind(backup_id)
    .bind(format!("{backup_id}.sqlite"))
    .execute(&database)
    .await
    .unwrap();
    add_job(&database, BACKUP_JOB_KIND, "global", backup_id).await;
    let job = queue::claim_global(&database, clock().unwrap(), BACKUP_JOB_KIND)
        .await
        .unwrap()
        .unwrap();
    backup::fail(&database, &job, clock().unwrap())
        .await
        .unwrap();

    assert_eq!(job_status(&database, BACKUP_JOB_KIND).await.0, "failed");
    let (state, error_code): (String, Option<String>) =
        sqlx::query_as("SELECT state, error_code FROM backups WHERE id = ?1")
            .bind(backup_id)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(
        (state.as_str(), error_code.as_deref()),
        ("failed", Some(backup::BACKUP_ERROR))
    );
}
