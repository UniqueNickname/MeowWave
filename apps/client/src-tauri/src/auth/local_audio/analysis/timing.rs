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
        record(&mut tx, &device, model, ms).await?;
    }
    tx.commit().await
}

async fn record(
    db: &mut SqliteConnection,
    device: &str,
    model: &str,
    elapsed_ms: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO embedding_analysis_timings (device_id,model_key,elapsed_ms) VALUES (?,?,?)",
    )
    .bind(device)
    .bind(model)
    .bind(elapsed_ms)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "DELETE FROM embedding_analysis_timings WHERE device_id=?1 AND model_key=?2
         AND sample_id NOT IN (SELECT sample_id FROM embedding_analysis_timings
           WHERE device_id=?1 AND model_key=?2 ORDER BY sample_id DESC LIMIT ?3)",
    )
    .bind(device)
    .bind(model)
    .bind(WINDOW)
    .execute(&mut *db)
    .await?;
    Ok(())
}

pub(super) async fn read(
    db: &mut SqliteConnection,
    device: &str,
    model: &str,
) -> Result<(i64, Option<i64>), sqlx::Error> {
    sqlx::query_as(
        "SELECT count(*), CAST(avg(elapsed_ms) AS INTEGER) FROM embedding_analysis_timings
         WHERE device_id=? AND model_key=?",
    )
    .bind(device)
    .bind(model)
    .fetch_one(db)
    .await
}

pub(super) fn estimate(phase: &str, remaining: i64, average_ms: Option<i64>) -> Option<i64> {
    if remaining <= 0 {
        return Some(0);
    }
    if !matches!(
        phase,
        "checking" | "verifying" | "claiming" | "analyzing" | "publishing" | "complete"
    ) {
        return None;
    }
    // A worker processes one recording per scan tick. Include the minimum
    // scheduling interval without adding it again for slower analysis cycles.
    average_ms.map(|ms| remaining.saturating_mul(ms.max(SCAN.as_millis() as i64)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::sync_snapshot::open_database;

    #[test]
    fn estimate_uses_scan_cadence_and_hides_blocked_work() {
        assert_eq!(estimate("analyzing", 10, Some(12_000)), Some(120_000));
        assert_eq!(estimate("checking", 10, Some(2_000)), Some(80_000));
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
        assert_eq!(read(&mut db, "pc", "model").await.unwrap(), (0, None));
        for n in 1..=35 {
            record(&mut db, "pc", "model", n * 1000).await.unwrap();
        }
        record(&mut db, "other", "model", 100).await.unwrap();
        record(&mut db, "pc", "new", 200).await.unwrap();
        db.close().await.unwrap();

        let mut db = open_database(&path).await.unwrap();
        assert_eq!(
            read(&mut db, "pc", "model").await.unwrap(),
            (30, Some(20_500))
        );
        assert_eq!(
            read(&mut db, "other", "model").await.unwrap(),
            (1, Some(100))
        );
        assert_eq!(read(&mut db, "pc", "new").await.unwrap(), (1, Some(200)));
    }
}
