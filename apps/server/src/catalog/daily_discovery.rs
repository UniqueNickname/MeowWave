//! At most one bounded external preparation pass per configured daily slot.
use std::time::Duration;

use sqlx::SqlitePool;

use super::Catalog;
use crate::auth::{now_ms, AuthFailure};

const SEED_ROUNDS: usize = 16;
const BUDGET: Duration = Duration::from_secs(90);

async fn reserve(db: &SqlitePool, now: i64) -> Result<Option<String>, sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let slots = crate::recommendations::current_slots(&mut tx, now).await?;
    let result = sqlx::query(
        "INSERT INTO recommendation_catalog_daily (slot, started_at)
         SELECT ?1, ?2 WHERE EXISTS (
             SELECT 1 FROM users u JOIN recommendation_readiness ready ON ready.id=u.id
             WHERE u.status='active' AND (ready.has_signals OR ready.created_at<=?2-86400000)
               AND EXISTS (
                 SELECT 1 FROM (SELECT 'daily_mix' AS kind, ?1 AS slot UNION ALL
                    SELECT 'weekly_releases',?3 UNION ALL SELECT 'thematic',?4) k
                 JOIN recommendation_schedules s ON s.kind=k.kind AND s.enabled
                 WHERE NOT EXISTS (SELECT 1 FROM recommendation_runs r
                     WHERE r.user_id=u.id AND r.kind=k.kind AND r.slot>=k.slot)
                 AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.scope=u.id
                     AND j.kind=k.kind AND j.slot=k.slot AND j.status='succeeded')
               )
         ) AND NOT EXISTS (SELECT 1 FROM recommendation_catalog_daily WHERE slot>=?1)
         ON CONFLICT(slot) DO NOTHING",
    )
    .bind(&slots.daily)
    .bind(now)
    .bind(&slots.weekly)
    .bind(&slots.thematic)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((result.rows_affected() == 1).then_some(slots.daily))
}

pub(crate) async fn prepare(catalog: &Catalog, now: i64) -> Result<(), AuthFailure> {
    if catalog.metadata.is_none() && catalog.discovery.is_none() {
        return Ok(());
    }
    let Some(slot) = reserve(&catalog.database, now).await? else {
        return Ok(());
    };
    // Persist the reservation before any network call. Interrupted/failed passes
    // are not replayed after restart; publish from available catalog evidence.
    let outcome = tokio::time::timeout(BUDGET, async {
        let _ = super::recommendation_metadata::refresh_relations(catalog).await;
        let _ = super::recommendation_metadata::refresh(catalog).await;
        for _ in 0..SEED_ROUNDS {
            let (official, discovery) = tokio::join!(
                super::recommendation_releases::refresh(catalog),
                super::recommendation_releases::deezer::refresh(catalog),
            );
            if !matches!(&official, Ok(true)) && !matches!(&discovery, Ok(true)) {
                break;
            }
            if official.is_err() || discovery.is_err() {
                eprintln!("Daily release preparation incomplete");
            }
        }
    })
    .await;
    // Song-specific radio is deliberately NOT called here. Only explicit radio
    // actions need that network operation.
    sqlx::query("UPDATE recommendation_catalog_daily SET finished_at=? WHERE slot=?")
        .bind(now_ms().ok_or(AuthFailure::Unavailable)?)
        .bind(&slot)
        .execute(&catalog.database)
        .await?;
    if outcome.is_err() {
        eprintln!("Daily catalog preparation reached its time budget");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reservations_survive_restart_and_advance_only_with_the_slot() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("daily.sqlite");
        let db = crate::open_database(&path).await.unwrap();
        crate::auth::bootstrap_admin(&db, "Owner", "password-for-daily-test")
            .await
            .unwrap();
        let now = now_ms().unwrap();
        sqlx::query("UPDATE users SET created_at=?")
            .bind(now - 172_800_000)
            .execute(&db)
            .await
            .unwrap();
        let (first, second) = tokio::join!(reserve(&db, now), reserve(&db, now));
        assert_ne!(first.unwrap().is_some(), second.unwrap().is_some());
        db.close().await;
        let db = crate::open_database(&path).await.unwrap();
        // Even without finished_at (interruption after reservation), do not
        // call providers again for this daily slot after a restart.
        assert_eq!(reserve(&db, now).await.unwrap(), None);
        let next = {
            let mut connection = db.acquire().await.unwrap();
            crate::recommendations::current_slots(&mut connection, now)
                .await
                .unwrap()
                .daily_next_at
        };
        assert_eq!(reserve(&db, next - 1).await.unwrap(), None);
        assert!(reserve(&db, next).await.unwrap().is_some());
    }
}
