use sqlx::SqlitePool;

use super::fixtures::{add_job, add_user};
use crate::scheduler::{queue, radio};

const DAY: i64 = 86_400_000;
const NOW: i64 = 1_767_248_000_000; // 2026-01-01, after the refresh clocks.

async fn fixture() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("radio.sqlite"))
        .await
        .unwrap();
    add_user(&db, "owner").await;
    (dir, db)
}

async fn station(db: &SqlitePool, id: &str, opened: i64, published: Option<i64>) {
    sqlx::query(
        "INSERT INTO radio_stations
        (id,user_id,seed_kind,seed_id,config_version,created_at,updated_at,carousel_updated_at)
        VALUES (?1,'owner','artist',?1,'fixture',0,?2,?3)",
    )
    .bind(id)
    .bind(opened)
    .bind(published)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn automatic_admission_limits_to_due_recent_and_deduplicates() {
    let (_dir, db) = fixture().await;
    station(&db, "due", NOW, Some(NOW - 4 * DAY)).await;
    station(&db, "fresh", NOW, Some(NOW - DAY)).await;
    station(&db, "idle", NOW - 35 * DAY, Some(NOW - 35 * DAY)).await;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    radio::admit(&mut tx, NOW).await.unwrap();
    radio::admit(&mut tx, NOW).await.unwrap();
    tx.commit().await.unwrap();
    let slots: Vec<String> = sqlx::query_scalar("SELECT slot FROM jobs")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(slots, ["auto/artist/due"]);
}

#[tokio::test]
async fn manual_force_all_persists_cursor_and_bounds_pending_children_after_restart() {
    let (dir, db) = fixture().await;
    for n in 0..31 {
        station(
            &db,
            &format!("station-{n:02}"),
            NOW - 45 * DAY,
            Some(NOW - DAY),
        )
        .await;
    }
    add_job(&db, radio::KIND, "owner", "force/all").await;
    sqlx::query("UPDATE jobs SET scheduled_at=? WHERE slot='force/all'")
        .bind(NOW)
        .execute(&db)
        .await
        .unwrap();
    let first = queue::claim(&db, NOW).await.unwrap().unwrap();
    assert_eq!(first.slot, "force/all");
    radio::process_at(&db, &first, &|| Ok(NOW)).await.unwrap();
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE slot LIKE 'single/%' AND status='queued'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(count, 12);
    db.close().await;
    let db = crate::open_database(&dir.path().join("radio.sqlite"))
        .await
        .unwrap();
    for step in 1..=4_i64 {
        // Model terminal work as completed; the test verifies durable
        // bounded admission separately from candidate selection.
        sqlx::query(
            "UPDATE jobs SET status='succeeded' WHERE slot LIKE 'single/%' AND status='queued'",
        )
        .execute(&db)
        .await
        .unwrap();
        let now = NOW + step * 10_000;
        let continued = queue::claim(&db, now).await.unwrap();
        if let Some(job) = continued {
            assert_eq!(job.id, first.id);
            radio::process_at(&db, &job, &|| Ok(now)).await.unwrap();
        }
    }
    let (children, distinct): (i64, i64) =
        sqlx::query_as("SELECT count(*),count(DISTINCT slot) FROM jobs WHERE slot LIKE 'single/%'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((children, distinct), (31, 31));
    let state: String = sqlx::query_scalar("SELECT status FROM jobs WHERE slot='force/all'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(state, "succeeded");
}

#[tokio::test]
async fn cancellation_keeps_budget_reserved_until_the_claim_stops() {
    let (_dir, db) = fixture().await;
    add_job(&db, radio::KIND, "owner", "single/station").await;
    add_job(&db, radio::KIND, "owner", "single/other").await;
    let job = queue::claim(&db, NOW).await.unwrap().unwrap();
    sqlx::query("UPDATE jobs SET cancellation_requested_at=? WHERE id=?")
        .bind(NOW)
        .bind(&job.id)
        .execute(&db)
        .await
        .unwrap();
    assert!(queue::claim(&db, NOW).await.unwrap().is_none());
    radio::process_at(&db, &job, &|| Ok(NOW)).await.unwrap();
    assert!(queue::finish_cancellation(&db, &job, NOW).await.unwrap());
    let cancelled: String = sqlx::query_scalar("SELECT error_code FROM jobs WHERE id=?")
        .bind(&job.id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(cancelled, "JOB_CANCELLED");
    let next = queue::claim(&db, NOW).await.unwrap().unwrap();
    assert_ne!(job.id, next.id);
}
