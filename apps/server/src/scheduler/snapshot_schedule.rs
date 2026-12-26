//! Bounded admission of the latest calendar slot; no backlog per missed date.
use sqlx::{SqliteConnection, SqlitePool};

use crate::auth::AuthFailure;

use super::calendar::{mechanism, Calendar};
use super::queue;

pub(super) const KINDS: [&str; 8] = [
    "daily_mix",
    "weekly_releases",
    "thematic",
    "acoustic",
    "discovery",
    "forgotten",
    "radio_recording",
    "radio_artist",
];

pub(super) async fn legacy_radio_auto(
    db: &mut SqliteConnection,
    now: i64,
) -> Result<bool, sqlx::Error> {
    // Already queued combined jobs from an older application are recognized
    // while migrating, but new automatic jobs always have independent kinds.
    Ok(mechanism(&mut *db, "radio_recording", now).await?.enabled
        && mechanism(db, "radio_artist", now).await?.enabled)
}

pub(super) async fn enqueue(
    database: &SqlitePool,
    now: i64,
    started_at: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    for kind in KINDS {
        let calendar = mechanism(&mut tx, kind, now).await?;
        coalesce(&mut tx, kind, &calendar, now).await?;
        if calendar.enabled && calendar.slot.starts >= calendar.automatic_after {
            admit(&mut tx, kind, &calendar, now, started_at).await?;
        }
    }
    super::radio::admit(&mut tx, now).await?;
    tx.commit().await
}

async fn coalesce(
    db: &mut SqliteConnection,
    kind: &str,
    calendar: &Calendar,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE jobs SET status='superseded', lease_until=NULL, finished_at=?3,
            pending_rerun=0, error_code='SCHEDULE_CHANGED'
         WHERE kind=?1 AND (slot<>?2 OR (NOT ?4 AND manual_priority=0))
           AND id IN (SELECT id FROM jobs WHERE kind=?1
             AND (slot<>?2 OR (NOT ?4 AND manual_priority=0))
             AND cancellation_requested_at IS NULL
             AND (status IN ('queued','retry') OR (status='running' AND lease_until<=?3))
             ORDER BY next_attempt_at,id LIMIT 128)",
    )
    .bind(kind)
    .bind(&calendar.slot.date)
    .bind(now)
    .bind(calendar.enabled && calendar.slot.starts >= calendar.automatic_after)
    .execute(db)
    .await?;
    Ok(())
}

async fn admit(
    db: &mut SqliteConnection,
    kind: &str,
    calendar: &Calendar,
    now: i64,
    started_at: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO jobs (id,kind,scope,slot,status,scheduled_at,next_attempt_at,enqueued_at)
         SELECT lower(hex(randomblob(16))), ?1, u.id, ?2, 'queued', ?3, ?4, ?4
         FROM users u JOIN recommendation_readiness r ON r.id=u.id
         WHERE u.status='active'
         AND (?1 IN ('radio_recording','radio_artist') OR r.has_signals OR r.created_at<=?4-86400000)
         AND (?1<>'discovery' OR EXISTS(SELECT 1 FROM taste_profiles t
                      WHERE t.user_id=u.id AND json_array_length(t.profile,'$.models')>0))
         AND (?1<>'forgotten' OR (
                    EXISTS(SELECT 1 FROM playback_attempts p
                      WHERE p.user_id=u.id AND p.qualified=1 AND p.terminal IS NOT 'skip')
                    AND (EXISTS(SELECT 1 FROM likes l WHERE l.user_id=u.id AND l.active)
                         OR EXISTS(SELECT 1 FROM saved_albums a WHERE a.user_id=u.id AND a.active)
                         OR EXISTS(SELECT 1 FROM playlists l JOIN playlist_items i
                             ON i.user_id=l.user_id AND i.playlist_id=l.id
                             WHERE l.user_id=u.id AND l.deleted_at IS NULL AND i.deleted_at IS NULL))))
         AND (?1<>'acoustic' OR EXISTS(SELECT 1 FROM taste_profiles t
                      WHERE t.user_id=u.id AND json_array_length(t.profile,'$.models')>0)
                   OR EXISTS(SELECT 1 FROM recommendation_acoustic_series a
                      WHERE a.user_id=u.id AND a.active_slot IS NOT NULL))
         AND NOT EXISTS(SELECT 1 FROM jobs j WHERE j.kind=?1 AND j.scope=u.id AND j.slot>=?2
                        AND (j.status='succeeded' OR (j.slot=?2 AND NOT (j.status='superseded'
                           AND coalesce(j.error_code,'')='SCHEDULE_CHANGED'))))
         AND (?1 NOT IN ('radio_recording','radio_artist') OR NOT EXISTS (
             SELECT 1 FROM jobs old WHERE old.kind='radio_seeds' AND old.scope=u.id
               AND old.slot>=?2 AND old.status='succeeded'
         ))
         AND (?1 NOT IN ('daily_mix','weekly_releases','thematic','acoustic','discovery','forgotten') OR NOT EXISTS (
             SELECT 1 FROM recommendation_runs w WHERE w.user_id=u.id AND w.kind=?1
             AND (w.slot>=?2 OR (?1 IN ('daily_mix','weekly_releases') AND NOT ?5 AND w.published_at>=?6))
         ))
         ORDER BY u.id LIMIT max(0,64-(SELECT count(*) FROM jobs q
            WHERE q.kind=?1 AND q.slot=?2 AND q.status IN ('queued','retry','running')))
         ON CONFLICT(kind,scope,slot) DO UPDATE SET status='queued', next_attempt_at=excluded.next_attempt_at,
            scheduled_at=excluded.scheduled_at,enqueued_at=excluded.enqueued_at,attempt=0,
            finished_at=NULL,error_code=NULL
         WHERE jobs.status='superseded' AND jobs.error_code='SCHEDULE_CHANGED' ",
    )
    .bind(kind)
    .bind(&calendar.slot.date)
    .bind(calendar.slot.starts)
    .bind(now)
    .bind(calendar.slot.starts > started_at)
    .bind(started_at - 86_400_000)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn dispatch(
    database: &SqlitePool,
    now: impl Fn() -> Result<i64, sqlx::Error>,
    require_weekly_preparation: bool,
) -> Result<(), sqlx::Error> {
    let workers: i64 =
        sqlx::query_scalar("SELECT max_concurrent FROM recommendation_dispatch WHERE id=1")
            .fetch_one(database)
            .await?;
    if workers == 2 {
        let (left, right) = tokio::join!(
            batch(database, &now, 2, require_weekly_preparation),
            batch(database, &now, 2, require_weekly_preparation)
        );
        left?;
        right
    } else {
        batch(database, &now, 4, require_weekly_preparation).await
    }
}

async fn batch(
    database: &SqlitePool,
    now: &impl Fn() -> Result<i64, sqlx::Error>,
    limit: u8,
    require_weekly_preparation: bool,
) -> Result<(), sqlx::Error> {
    for _ in 0..limit {
        let Some(job) = queue::claim_prepared(database, now()?, require_weekly_preparation).await?
        else {
            break;
        };
        let baseline = super::process_usage::sample();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(25),
            super::recommendations::process_at(database, &job, now),
        )
        .await;
        let measurement = super::process_usage::measure(baseline);
        if queue::finish_cancellation(database, &job, now()?).await? {
            super::process_usage::save(database, &job, measurement).await;
            continue;
        }
        let code = match result {
            Ok(Ok(())) => {
                super::process_usage::save(database, &job, measurement).await;
                continue;
            }
            Ok(Err(AuthFailure::DatabaseSnapshotBusy)) => "SNAPSHOT_DB_BUSY",
            Err(_) => "SNAPSHOT_TIMEOUT",
            Ok(Err(_)) => queue::SNAPSHOT_ERROR,
        };
        // Report only a stable category; no user information, SQL or paths.
        eprintln!(
            "{}",
            serde_json::json!({"event":"recommendation_attempt_failed","code":code})
        );
        queue::retry(database, &job, now()?, code).await?;
        super::process_usage::save(database, &job, measurement).await;
    }
    Ok(())
}
