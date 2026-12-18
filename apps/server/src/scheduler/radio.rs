//! Scheduler 07 shares the same heavy-job budget, leases and retry rules.
use serde_json::{json, Value};
use sqlx::{SqliteConnection, SqlitePool};

use crate::recommendations::{radio_lifecycle::Policy, radio_snapshot as snapshot, SeedKind};

use super::{queue, queue::Claimed};

pub(super) const KIND: &str = "radio_snapshots";
const BATCH: i64 = 12;

fn calendar_kind(kind: SeedKind) -> &'static str {
    match kind {
        SeedKind::Recording => "radio_recording",
        SeedKind::Artist => "radio_artist",
    }
}
const COOLDOWN: i64 = 21_600_000;

pub(super) async fn admit(db: &mut SqliteConnection, now: i64) -> Result<(), sqlx::Error> {
    for kind in [SeedKind::Recording, SeedKind::Artist] {
        let policy = Policy::read(db, kind).await?;
        let calendar = super::calendar::mechanism(&mut *db, calendar_kind(kind), now).await?;
        if !policy.enabled || calendar.slot.starts < calendar.automatic_after {
            continue;
        }
        let (due, active) = policy.cutoffs(now)?;
        sqlx::query(
            "INSERT INTO jobs(id,kind,scope,slot,status,scheduled_at,next_attempt_at,enqueued_at)
             SELECT lower(hex(randomblob(16))),?1,s.user_id,'auto/'||?3||'/'||s.id,'queued',?2,?2,?2
             FROM radio_stations s JOIN users u ON s.user_id=u.id
             LEFT JOIN jobs j ON j.kind=?1 AND j.scope=s.user_id AND j.slot='auto/'||?3||'/'||s.id
             WHERE u.status='active' AND s.seed_kind=?3
               AND ((s.source='user' AND s.updated_at>=?5) OR (s.source='daily' AND s.daily_visible=1))
               AND (s.carousel_updated_at IS NULL OR s.carousel_updated_at<?4)
               AND coalesce(s.snapshot_retry_at,0)<=?2
               AND (j.id IS NULL OR (j.status IN ('succeeded','failed','superseded') AND coalesce(j.finished_at,0)<=?2-?6))
             ORDER BY coalesce(s.carousel_updated_at,0),s.id
             LIMIT max(0,?7-(SELECT count(*) FROM jobs q WHERE q.kind=?1 AND q.slot LIKE 'auto/'||?3||'/%'
                              AND q.status IN ('queued','retry','running')))
             ON CONFLICT(kind,scope,slot) DO UPDATE SET status='queued',next_attempt_at=excluded.next_attempt_at,
               scheduled_at=excluded.scheduled_at,enqueued_at=excluded.enqueued_at,attempt=0,
               finished_at=NULL,error_code=NULL,generation_revision=jobs.generation_revision+1",
        )
        .bind(KIND)
        .bind(now)
        .bind(kind.as_str())
        .bind(due)
        .bind(active)
        .bind(COOLDOWN)
        .bind(BATCH / 2)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Station {
    id: String,
    seed_kind: String,
    seed_id: String,
    source: String,
    daily_visible: bool,
    updated_at: i64,
    snapshot_retry_at: Option<i64>,
}

const STATION: &str = "id,seed_kind,seed_id,source,daily_visible,updated_at,snapshot_retry_at";

pub(super) async fn process_at(
    database: &SqlitePool,
    job: &Claimed,
    clock: &impl Fn() -> Result<i64, sqlx::Error>,
) -> Result<(), sqlx::Error> {
    let now = clock()?;
    let mut tx = database.begin().await?;
    if !queue::owns_lease(&mut tx, job, now).await? {
        return tx.rollback().await;
    }
    let (mode, target) = job.slot.split_once('/').unwrap_or_default();
    if matches!(mode, "due" | "force") {
        return pump(tx, job, mode == "force", now).await;
    }
    if !matches!(mode, "auto" | "single") {
        return Err(sqlx::Error::Protocol("Unknown station refresh mode".into()));
    }
    let station: Option<Station> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {STATION} FROM radio_stations WHERE id=? AND user_id=?"
    )))
    .bind(target.rsplit('/').next().unwrap_or(target))
    .bind(&job.scope)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(station) = station {
        run_station(&mut tx, job, station, mode == "single", clock).await?;
    }
    let end = clock()?;
    if !queue::owns_lease(&mut tx, job, end).await? {
        return tx.rollback().await;
    }
    queue::complete(&mut tx, job, end).await?;
    tx.commit().await
}

async fn run_station(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Claimed,
    station: Station,
    force: bool,
    clock: &impl Fn() -> Result<i64, sqlx::Error>,
) -> Result<(), sqlx::Error> {
    let now = clock()?;
    let kind = SeedKind::from_storage(&station.seed_kind);
    let policy = Policy::read(tx, kind).await?;
    let prior = snapshot::latest(tx, &station.id).await.map_err(failed)?;
    let (expected, reason) = instruction(tx, job).await?;
    if expected
        .is_some_and(|revision| revision != prior.as_ref().map_or(0, |snapshot| snapshot.revision))
    {
        return Ok(()); // A lazy or another refresh already produced a newer revision.
    }
    let calendar = super::calendar::mechanism(tx, calendar_kind(kind), now).await?;
    if !force
        && (!policy.enabled
            || (!job.manual_priority && calendar.slot.starts < calendar.automatic_after)
            || !policy.due(prior.as_ref(), now)?
            || station.snapshot_retry_at.is_some_and(|at| at > now)
            || (station.source == "daily" && !station.daily_visible)
            || (station.source == "user" && station.updated_at < policy.cutoffs(now)?.1))
    {
        return Ok(());
    }
    let seed = if matches!(kind, SeedKind::Recording) {
        let canonical: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM recordings WHERE id=? AND merged_to IS NULL)",
        )
        .bind(&station.seed_id)
        .fetch_one(&mut **tx)
        .await?;
        if canonical {
            Some(station.seed_id)
        } else {
            crate::catalog::resolve_track(tx, &station.seed_id)
                .await
                .map_err(failed)?
                .map(|track| track.id.to_string())
        }
    } else {
        Some(station.seed_id)
    };
    let Some(seed) = seed else { return Ok(()) };
    let (mut draft, _) = snapshot::prepare(tx, &job.scope, kind, &seed, now, true)
        .await
        .map_err(failed)?;
    if !draft.catalog_still_current().await.map_err(failed)? {
        return Err(sqlx::Error::Protocol(
            "Radio catalog generation changed".into(),
        ));
    }
    let end = clock()?;
    if !queue::owns_lease(tx, job, end).await? {
        return Ok(());
    }
    if draft.has_tracks() {
        draft
            .set_refresh_reason(reason.as_deref().unwrap_or(if force {
                "manual"
            } else {
                "scheduled"
            }))
            .map_err(failed)?;
        draft.publish(tx, &station.id, end).await.map_err(failed)?;
    } else {
        sqlx::query("UPDATE radio_stations SET snapshot_retry_at=? WHERE id=?")
            .bind(end + crate::recommendations::radio_lifecycle::RETRY_MS)
            .bind(&station.id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

fn failed(error: crate::auth::AuthFailure) -> sqlx::Error {
    sqlx::Error::Protocol(format!("Station snapshot preparation failed: {error:?}"))
}

async fn details(db: &mut SqliteConnection, job: &Claimed) -> Result<Value, sqlx::Error> {
    let data: Option<String> = sqlx::query_scalar("SELECT details FROM jobs WHERE id=?")
        .bind(&job.id)
        .fetch_one(db)
        .await?;
    Ok(data
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or(Value::Null))
}

async fn instruction(
    db: &mut SqliteConnection,
    job: &Claimed,
) -> Result<(Option<i64>, Option<String>), sqlx::Error> {
    let info = details(db, job).await?;
    Ok((
        info["expected"].as_i64(),
        info["reason"].as_str().map(str::to_owned),
    ))
}

/// Durable, keyset-paginated fan-out. One parent never scores a backlog under
/// one lease. Each child uses a separate fenced attempt and a reserved revision.
async fn pump(
    mut tx: sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Claimed,
    force: bool,
    now: i64,
) -> Result<(), sqlx::Error> {
    let info = details(&mut tx, job).await?;
    let cursor = if info["generation"].as_i64() == Some(job.generation_revision) {
        info["after"].as_str().unwrap_or("")
    } else {
        ""
    };
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE kind=? AND scope=? AND slot LIKE 'single/%'
         AND status IN ('queued','retry','running')",
    )
    .bind(KIND)
    .bind(&job.scope)
    .fetch_one(&mut *tx)
    .await?;
    let room = (BATCH - waiting).max(0);
    let rows: Vec<(String, String, Option<i64>, i64)> = sqlx::query_as(
        "SELECT s.id,s.seed_kind,s.carousel_updated_at,
                coalesce((SELECT max(v.revision) FROM radio_station_snapshots v WHERE v.station_id=s.id),0)
         FROM radio_stations s WHERE s.user_id=? AND s.id>? AND s.created_at<=
              (SELECT scheduled_at FROM jobs WHERE id=?) ORDER BY s.id LIMIT ?",
    )
    .bind(&job.scope)
    .bind(cursor)
    .bind(&job.id)
    .bind(room)
    .fetch_all(&mut *tx)
    .await?;
    for (id, seed_kind, updated, expected) in &rows {
        let policy = Policy::read(&mut tx, SeedKind::from_storage(seed_kind)).await?;
        let due = match updated {
            Some(at) => policy.due_at(*at)? <= now,
            None => true,
        };
        if force || due {
            sqlx::query(
                "INSERT INTO jobs(id,kind,scope,slot,status,scheduled_at,next_attempt_at,enqueued_at,manual_priority,details)
                 VALUES (lower(hex(randomblob(16))),?1,?2,'single/'||?3,'queued',?4,?4,?4,1,?5)
                 ON CONFLICT(kind,scope,slot) DO UPDATE SET status='queued',scheduled_at=?4,
                   next_attempt_at=?4,enqueued_at=?4,finished_at=NULL,attempt=0,error_code=NULL,
                   generation_revision=jobs.generation_revision+1,details=?5,manual_priority=1
                 WHERE jobs.status IN ('succeeded','failed','superseded')",
            )
            .bind(KIND)
            .bind(&job.scope)
            .bind(id)
            .bind(now)
            .bind(json!({ "expected": expected, "reason": if force { "manual_force_all" } else { "manual_due" } }).to_string())
            .execute(&mut *tx)
            .await?;
        }
    }
    if room > 0 && (rows.len() as i64) < room {
        // Prevent a later direct retry from inheriting the completed cursor.
        sqlx::query("UPDATE jobs SET details=NULL WHERE id=? AND fence=?")
            .bind(&job.id)
            .bind(job.fence)
            .execute(&mut *tx)
            .await?;
        queue::complete(&mut tx, job, now).await?;
    } else {
        let progress = rows.last().map_or(cursor, |row| row.0.as_str());
        sqlx::query("UPDATE jobs SET details=? WHERE id=? AND fence=?")
            .bind(json!({"generation":job.generation_revision,"after":progress}).to_string())
            .bind(&job.id)
            .bind(job.fence)
            .execute(&mut *tx)
            .await?;
        queue::continue_at(&mut tx, job, now, now + 5_000).await?;
    }
    tx.commit().await
}
