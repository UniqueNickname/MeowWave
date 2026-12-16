//! Recent real lookups, scoped to this device and profile. Cache hits and
//! transient failures never count as completed searches.
use std::time::Instant;

use sqlx::SqliteConnection;
use uuid::Uuid;

const WINDOW: i64 = 30;
// Match the library backfill's 2500 ms scheduling cadence.
const TICK_MS: i64 = 2_500;
const MAX_CONTINUOUS_GAP_MS: i64 = 120_000;

pub(super) async fn record(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
    started: Instant,
) {
    let elapsed = started.elapsed().as_millis().clamp(1, i64::MAX as u128) as i64;
    if save(db, device, recording, elapsed, super::lookup::now())
        .await
        .is_err()
    {
        eprintln!("Lyrics: timing write failed");
    }
}

async fn save(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
    elapsed: i64,
    now: i64,
) -> Result<(), sqlx::Error> {
    let device = device.to_string();
    let previous: Option<i64> = sqlx::query_scalar(
        "SELECT finished_at FROM lyrics_lookup_timings WHERE device_id=?
         ORDER BY sample_id DESC LIMIT 1",
    )
    .bind(&device)
    .fetch_optional(&mut *db)
    .await?;
    let scheduled = elapsed
        .saturating_add(TICK_MS - 1)
        .saturating_div(TICK_MS)
        .saturating_mul(TICK_MS);
    // Consecutive completions capture provider throttling, cache sweeps and
    // scheduling delays. Do not treat a long shutdown as active search time.
    let gap = previous
        .and_then(|last| now.checked_sub(last))
        .filter(|gap| (1..=MAX_CONTINUOUS_GAP_MS).contains(gap))
        .unwrap_or(0);
    let cycle = scheduled.max(gap);
    sqlx::query(
        "INSERT INTO lyrics_lookup_timings(device_id,elapsed_ms,cycle_ms,finished_at)
         SELECT ?,?,?,? WHERE EXISTS(SELECT 1 FROM managed_audio WHERE recording_id=?)",
    )
    .bind(&device)
    .bind(elapsed)
    .bind(cycle)
    .bind(now)
    .bind(recording.to_string())
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "DELETE FROM lyrics_lookup_timings WHERE device_id=?1
         AND sample_id NOT IN (SELECT sample_id FROM lyrics_lookup_timings
           WHERE device_id=?1 ORDER BY sample_id DESC LIMIT ?2)",
    )
    .bind(device)
    .bind(WINDOW)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn read(
    db: &mut SqliteConnection,
    device: Uuid,
) -> Result<(i64, Option<i64>, Option<i64>), sqlx::Error> {
    sqlx::query_as(
        "SELECT count(*), CAST(avg(elapsed_ms) AS INTEGER), CAST(avg(cycle_ms) AS INTEGER)
         FROM lyrics_lookup_timings WHERE device_id=?",
    )
    .bind(device.to_string())
    .fetch_one(db)
    .await
}

pub(super) fn estimate(pending: i64, cycle_ms: Option<i64>) -> Option<i64> {
    if pending <= 0 {
        return Some(0);
    }
    cycle_ms.map(|ms| pending.saturating_mul(ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;
    use sqlx::Connection;

    #[test]
    fn estimate_counts_the_entire_pending_queue() {
        assert_eq!(estimate(785, Some(5_000)), Some(3_925_000));
        assert_eq!(estimate(785, None), None);
        assert_eq!(estimate(0, None), Some(0));
    }

    #[tokio::test]
    async fn lookup_samples_are_bounded_persistent_and_device_scoped() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profile.sqlite");
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4();
        let mut db = open_database(&path).await.unwrap();
        sqlx::query(
            "INSERT INTO managed_audio (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,extension,relative_path) VALUES
             (?,'asset','Song',100,zeroblob(32),1000,0,'flac','Artist/Album/Song.flac')",
        )
        .bind(recording.to_string())
        .execute(&mut db)
        .await
        .unwrap();

        save(&mut db, device, Uuid::new_v4(), 1, 0).await.unwrap();
        assert_eq!(read(&mut db, device).await.unwrap(), (0, None, None));
        for n in 1..=35 {
            save(&mut db, device, recording, 1000, n * 5000)
                .await
                .unwrap();
        }
        let other = Uuid::new_v4();
        save(&mut db, other, recording, 3000, 0).await.unwrap();
        db.close().await.unwrap();

        let mut db = open_database(&path).await.unwrap();
        assert_eq!(
            read(&mut db, device).await.unwrap(),
            (30, Some(1000), Some(5000))
        );
        assert_eq!(
            read(&mut db, other).await.unwrap(),
            (1, Some(3000), Some(5000))
        );
        save(&mut db, other, recording, 1000, 500_000)
            .await
            .unwrap();
        assert_eq!(
            read(&mut db, other).await.unwrap(),
            (2, Some(2000), Some(3750))
        );
    }
}
