//! Recent successful local analysis timings, separate from server cache hits.
use sqlx::{Connection, SqliteConnection};

use super::{Scope, VerifiedFile, SCAN};

const WINDOW: i64 = 30;

pub(super) async fn complete(
    db: &mut SqliteConnection,
    scope: &Scope,
    file: &VerifiedFile,
    model: &str,
    elapsed_ms: Option<i64>,
    parallelism: u8,
) -> Result<(), sqlx::Error> {
    let device = scope.device.to_string();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let result = sqlx::query(
        "UPDATE local_embedding_analysis SET complete=1
         WHERE device_id=? AND recording_id=? AND asset_id=? AND model_key=? AND complete=0",
    )
    .bind(&device)
    .bind(file.recording.to_string())
    .bind(&file.asset_id)
    .bind(model)
    .execute(&mut *tx)
    .await?;
    if let Some(ms) = elapsed_ms.filter(|_| result.rows_affected() == 1) {
        record(&mut tx, &device, model, ms, parallelism).await?;
    }
    tx.commit().await
}

async fn record(
    db: &mut SqliteConnection,
    device: &str,
    model: &str,
    elapsed_ms: i64,
    parallelism: u8,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO embedding_analysis_timings (device_id,model_key,elapsed_ms,parallelism) VALUES (?,?,?,?)",
    )
    .bind(device)
    .bind(model)
    .bind(elapsed_ms)
    .bind(i64::from(parallelism))
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "DELETE FROM embedding_analysis_timings WHERE device_id=?1 AND model_key=?2 AND parallelism=?3
         AND sample_id NOT IN (SELECT sample_id FROM embedding_analysis_timings
           WHERE device_id=?1 AND model_key=?2 AND parallelism=?3 ORDER BY sample_id DESC LIMIT ?4)",
    )
    .bind(device)
    .bind(model)
    .bind(i64::from(parallelism))
    .bind(WINDOW)
    .execute(&mut *db)
    .await?;
    Ok(())
}

pub(super) async fn record_batch(
    db: &mut SqliteConnection,
    device: &str,
    model: &str,
    parallelism: u8,
    elapsed_ms: i64,
    completed: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "INSERT INTO embedding_analysis_batch_timings
         (device_id,model_key,parallelism,elapsed_ms,completed) VALUES (?,?,?,?,?)",
    )
    .bind(device)
    .bind(model)
    .bind(i64::from(parallelism))
    .bind(elapsed_ms.max(SCAN.as_millis() as i64))
    .bind(completed)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM embedding_analysis_batch_timings WHERE device_id=?1 AND model_key=?2 AND parallelism=?3
         AND sample_id NOT IN (SELECT sample_id FROM embedding_analysis_batch_timings
           WHERE device_id=?1 AND model_key=?2 AND parallelism=?3 ORDER BY sample_id DESC LIMIT ?4)",
    )
    .bind(device)
    .bind(model)
    .bind(i64::from(parallelism))
    .bind(WINDOW)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

pub(super) async fn read(
    db: &mut SqliteConnection,
    device: &str,
    model: &str,
    parallelism: u8,
) -> Result<(i64, Option<i64>, Option<i64>), sqlx::Error> {
    let (samples, average): (i64, Option<i64>) = sqlx::query_as(
        "SELECT count(*), CAST(avg(elapsed_ms) AS INTEGER) FROM embedding_analysis_timings
         WHERE device_id=? AND model_key=? AND parallelism=?",
    )
    .bind(device)
    .bind(model)
    .bind(i64::from(parallelism))
    .fetch_one(&mut *db)
    .await?;
    let rate: Option<i64> = sqlx::query_scalar(
        "SELECT CAST(sum(elapsed_ms)/sum(completed) AS INTEGER)
         FROM embedding_analysis_batch_timings WHERE device_id=? AND model_key=? AND parallelism=?",
    )
    .bind(device)
    .bind(model)
    .bind(i64::from(parallelism))
    .fetch_one(db)
    .await?;
    let rate = rate.or_else(|| {
        if parallelism == 1 {
            average.map(|ms| ms.max(SCAN.as_millis() as i64))
        } else {
            None
        }
    });
    Ok((samples, average, rate))
}

pub(super) fn estimate(phase: &str, remaining: i64, rate_ms: Option<i64>) -> Option<i64> {
    if remaining <= 0 {
        return Some(0);
    }
    if !matches!(
        phase,
        "checking" | "verifying" | "claiming" | "analyzing" | "publishing" | "complete"
    ) {
        return None;
    }
    rate_ms.map(|ms| remaining.saturating_mul(ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::sync_snapshot::open_database;

    #[test]
    fn estimate_uses_scan_cadence_and_hides_blocked_work() {
        assert_eq!(estimate("analyzing", 10, Some(12_000)), Some(120_000));
        assert_eq!(estimate("checking", 10, Some(2_000)), Some(20_000));
        assert_eq!(estimate("analyzing", 10, None), None);
        assert_eq!(estimate("paused", 10, Some(12_000)), None);
        assert_eq!(estimate("idle", 10, Some(12_000)), None);
        assert_eq!(estimate("idle", 0, None), Some(0));
    }

    #[tokio::test]
    async fn timings_survive_restart_and_are_scoped_and_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.sqlite");
        let mut db = open_database(&path).await.unwrap();
        assert_eq!(
            read(&mut db, "pc", "model", 1).await.unwrap(),
            (0, None, None)
        );
        for n in 1..=35 {
            record(&mut db, "pc", "model", n * 1000, 1).await.unwrap();
        }
        record(&mut db, "other", "model", 100, 1).await.unwrap();
        record(&mut db, "pc", "new", 200, 1).await.unwrap();
        record(&mut db, "pc", "model", 40_000, 5).await.unwrap();
        record_batch(&mut db, "pc", "model", 5, 50_000, 5)
            .await
            .unwrap();
        record_batch(&mut db, "pc", "model", 5, 60_000, 3)
            .await
            .unwrap();
        db.close().await.unwrap();

        let mut db = open_database(&path).await.unwrap();
        assert_eq!(
            read(&mut db, "pc", "model", 1).await.unwrap(),
            (30, Some(20_500), Some(20_500))
        );
        assert_eq!(
            read(&mut db, "other", "model", 1).await.unwrap(),
            (1, Some(100), Some(8_000))
        );
        assert_eq!(
            read(&mut db, "pc", "new", 1).await.unwrap(),
            (1, Some(200), Some(8_000))
        );
        assert_eq!(
            read(&mut db, "pc", "model", 5).await.unwrap(),
            (1, Some(40_000), Some(13_750))
        );
        assert_eq!(
            read(&mut db, "pc", "model", 3).await.unwrap(),
            (0, None, None)
        );
    }
}
