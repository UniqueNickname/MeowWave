//! Release preparation follows the weekly mechanism's independent slot.
//! A manual generation is a separate bounded pass, even if today's
//! automatic pass already finished. Reservations survive process restarts.
use std::time::Duration;

use sqlx::SqlitePool;

use crate::auth::{now_ms, AuthFailure};
use crate::catalog::Catalog;
use crate::scheduler::calendar::mechanism;

const BUDGET: Duration = Duration::from_secs(90);
const SEED_ROUNDS: usize = 16;

#[derive(Debug)]
pub(in crate::catalog) struct ReleasePass {
    pub(in crate::catalog) slot: String,
    pub(in crate::catalog) next_at: i64,
    pub(in crate::catalog) started_at: i64,
    pub(in crate::catalog) manual: bool,
}

impl ReleasePass {
    pub(in crate::catalog) fn manual_cutoff(&self) -> Option<i64> {
        self.manual.then_some(self.started_at)
    }
}

async fn reserve(db: &SqlitePool, now: i64) -> Result<Option<ReleasePass>, sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let calendar = mechanism(&mut tx, "weekly_releases", now).await?;
    let slot = &calendar.slot.date;
    // Do not start a second pass while a previous reservation might still
    // be doing network I/O; after its budget expires, cached data can publish.
    let busy: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_weekly_preparation
         WHERE slot=? AND finished_at IS NULL AND started_at>?)",
    )
    .bind(slot)
    .bind(now - 90_000)
    .fetch_one(&mut *tx)
    .await?;
    if busy {
        tx.commit().await?;
        return Ok(None);
    }
    sqlx::query("DELETE FROM recommendation_weekly_preparation WHERE slot<date(?,'-14 days')")
        .bind(slot)
        .execute(&mut *tx)
        .await?;
    // One shared pass can prepare all already queued manual requests for
    // this slot; a new generation admitted later receives its own reservation.
    let manual = sqlx::query(
        "INSERT INTO recommendation_weekly_preparation(slot,request_key,started_at)
         SELECT j.slot,'manual/'||j.id||'/'||j.generation_revision,?2
         FROM jobs j JOIN users u ON u.id=j.scope
         WHERE j.kind='weekly_releases' AND j.slot=?1 AND j.manual_priority
           AND u.status='active' AND j.cancellation_requested_at IS NULL
           AND ((j.status IN ('queued','retry') AND j.next_attempt_at<=?2)
                OR (j.status='running' AND j.lease_until<=?2))
           AND NOT EXISTS(SELECT 1 FROM recommendation_weekly_preparation p
              WHERE p.slot=j.slot AND p.request_key='manual/'||j.id||'/'||j.generation_revision)
         ORDER BY j.next_attempt_at,j.id LIMIT 64
         ON CONFLICT(slot,request_key) DO NOTHING",
    )
    .bind(slot)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    let automatic = if calendar.enabled && calendar.slot.starts >= calendar.automatic_after {
        sqlx::query(
            "INSERT INTO recommendation_weekly_preparation(slot,request_key,started_at)
             SELECT ?1,'automatic',?2 WHERE EXISTS(
                 SELECT 1 FROM jobs j JOIN users u ON u.id=j.scope
                 WHERE j.kind='weekly_releases' AND j.slot=?1 AND NOT j.manual_priority
                   AND u.status='active' AND j.cancellation_requested_at IS NULL
                   AND ((j.status IN ('queued','retry') AND j.next_attempt_at<=?2)
                     OR (j.status='running' AND j.lease_until<=?2))
             ) OR EXISTS(
                 SELECT 1 FROM users u JOIN recommendation_readiness r ON r.id=u.id
                 WHERE u.status='active' AND (r.has_signals OR r.created_at<=?2-86400000)
                 AND NOT EXISTS(SELECT 1 FROM recommendation_runs w
                   WHERE w.user_id=u.id AND w.kind='weekly_releases' AND w.slot>=?1)
                 AND NOT EXISTS(SELECT 1 FROM jobs j WHERE j.scope=u.id
                   AND j.kind='weekly_releases' AND j.slot>=?1 AND j.status='succeeded'))
             ON CONFLICT(slot,request_key) DO NOTHING",
        )
        .bind(slot)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0
    } else {
        false
    };
    tx.commit().await?;
    Ok((manual || automatic).then_some(ReleasePass {
        slot: calendar.slot.date,
        next_at: calendar.slot.next,
        started_at: now,
        manual,
    }))
}

pub(super) async fn prepare(catalog: &Catalog, now: i64) -> Result<(), AuthFailure> {
    let Some(pass) = reserve(&catalog.database, now).await? else {
        return Ok(());
    };
    let mut official_attempts = 0usize;
    let mut deezer_attempts = 0usize;
    let mut errors = 0usize;
    let outcome = tokio::time::timeout(BUDGET, async {
        for _ in 0..SEED_ROUNDS {
            if now_ms().is_none_or(|now| now >= pass.next_at) {
                break;
            }
            let (official, discovery) = tokio::join!(
                crate::catalog::recommendation_releases::refresh(catalog, &pass),
                crate::catalog::recommendation_releases::deezer::refresh(catalog, &pass),
            );
            official_attempts += usize::from(matches!(&official, Ok(true)));
            deezer_attempts += usize::from(matches!(&discovery, Ok(true)));
            errors += usize::from(official.is_err()) + usize::from(discovery.is_err());
            if !matches!(&official, Ok(true)) && !matches!(&discovery, Ok(true)) {
                break;
            }
        }
    })
    .await;
    sqlx::query(
        "UPDATE recommendation_weekly_preparation SET finished_at=?
         WHERE slot=? AND started_at=? AND finished_at IS NULL",
    )
    .bind(now_ms().ok_or(AuthFailure::Unavailable)?)
    .bind(&pass.slot)
    .bind(pass.started_at)
    .execute(&catalog.database)
    .await?;
    eprintln!(
        "{}",
        serde_json::json!({
            "event": "weekly_release_preparation",
            "slot": pass.slot,
            "manual": pass.manual,
            "musicbrainz_configured": catalog.metadata.is_some(),
            "deezer_configured": catalog.discovery.is_some(),
            "musicbrainz_seeds": official_attempts,
            "deezer_seeds": deezer_attempts,
            "errors": errors,
            "budget_exhausted": outcome.is_err(),
        })
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn fixture() -> (tempfile::TempDir, SqlitePool, String) {
        let directory = tempfile::tempdir().unwrap();
        let db = crate::open_database(&directory.path().join("weekly.sqlite"))
            .await
            .unwrap();
        crate::auth::bootstrap_admin(&db, "Owner", "password-for-weekly-test")
            .await
            .unwrap();
        sqlx::query("UPDATE users SET created_at=0;")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE schedule_config SET timezone='UTC',version=2")
            .execute(&db)
            .await
            .unwrap();
        let user: String = sqlx::query_scalar("SELECT id FROM users")
            .fetch_one(&db)
            .await
            .unwrap();
        (directory, db, user)
    }

    fn timestamp(value: &str) -> i64 {
        value.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    #[tokio::test]
    async fn independent_weekly_boundary_and_manual_generation_each_reserve_once() {
        let (_directory, db, user) = fixture().await;
        let before = timestamp("2026-12-26T05:00:00Z");
        let boundary = timestamp("2026-12-26T05:05:00Z");
        let prior = reserve(&db, before).await.unwrap().unwrap();
        assert_eq!(prior.slot, "2026-12-25");
        assert!(!prior.manual);
        // The daily mix's 05:00 pass cannot consume the new 05:05 slot.
        let current = reserve(&db, boundary).await.unwrap().unwrap();
        assert_eq!(current.slot, "2026-12-26");
        assert!(!current.manual);
        assert!(reserve(&db, boundary + 90_001).await.unwrap().is_none());

        // Simulate an explicit manual rerun even after a completed
        // automatic reservation, with automatic scheduling disabled.
        sqlx::query("UPDATE recommendation_schedules SET enabled=0 WHERE kind='weekly_releases'")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO jobs(id,kind,scope,slot,status,scheduled_at,next_attempt_at,manual_priority,generation_revision)
             VALUES('manual','weekly_releases',?,'2026-12-26','queued',?,?,1,2)",
        )
        .bind(&user)
        .bind(boundary)
        .bind(boundary)
        .execute(&db)
        .await
        .unwrap();
        let manual_at = boundary + 100_000;
        let manual = reserve(&db, manual_at).await.unwrap().unwrap();
        assert_eq!(manual.manual_cutoff(), Some(manual_at));
        assert!(reserve(&db, manual_at + 90_001).await.unwrap().is_none());
        sqlx::query("UPDATE jobs SET generation_revision=3 WHERE id='manual'")
            .execute(&db)
            .await
            .unwrap();
        assert!(
            reserve(&db, manual_at + 100_000)
                .await
                .unwrap()
                .unwrap()
                .manual
        );
    }
}
