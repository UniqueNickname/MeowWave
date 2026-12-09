use sqlx::{SqliteConnection, SqlitePool};
use time::OffsetDateTime;

use super::{projection, Event, Neighbor};

pub(super) const DAY_MS: i64 = 86_400_000;

pub(super) fn day_label(day: i64) -> Result<String, sqlx::Error> {
    Ok(OffsetDateTime::from_unix_timestamp(day * (DAY_MS / 1000))
        .map_err(|error| sqlx::Error::Encode(Box::new(error)))?
        .date()
        .to_string())
}

struct AttemptKey<'a> {
    user: &'a str,
    device: &'a str,
    id: &'a str,
    recording: &'a str,
}

#[derive(PartialEq, Eq, sqlx::FromRow)]
struct Counts {
    started_at: i64,
    qualified: i64,
    skips: i64,
    full: i64,
    repeats: i64,
}

#[derive(Default)]
struct Delta {
    listened_ms: i64,
    qualified: i64,
    skips: i64,
    full: i64,
    repeats: i64,
}

pub(super) async fn apply(
    database: &mut SqliteConnection,
    user: &str,
    device: &str,
    event: &Event,
    wall_at: i64,
    neighbors: &[Neighbor],
) -> Result<(), sqlx::Error> {
    let key = AttemptKey {
        user,
        device,
        id: &event.attempt_id.to_string(),
        recording: &event.recording_id.to_string(),
    };
    let before = attempt_counts(database, &key).await?;
    projection::apply(database, user, device, event, wall_at).await?;
    let after = attempt_counts(database, &key).await?;
    if before != after {
        if let Some(counts) = before {
            adjust_counts(database, &key, counts, -1).await?;
        }
        if let Some(counts) = after {
            adjust_counts(database, &key, counts, 1).await?;
        }
    }

    let previous_ms = neighbors
        .iter()
        .find(|row| row.seq < event.seq)
        .map_or(0, |row| row.played_ms);
    replace_interval(
        database,
        &key,
        event.seq,
        wall_at,
        0,
        event.played_ms - previous_ms,
    )
    .await?;
    if let Some(next) = neighbors.iter().find(|row| row.seq > event.seq) {
        replace_interval(
            database,
            &key,
            next.seq,
            next.wall_at,
            next.played_ms - previous_ms,
            next.played_ms - event.played_ms,
        )
        .await?;
    }
    Ok(())
}

async fn replace_interval(
    database: &mut SqliteConnection,
    key: &AttemptKey<'_>,
    seq: i64,
    ended_at: i64,
    previous_ms: i64,
    listened_ms: i64,
) -> Result<(), sqlx::Error> {
    let started_at = ended_at - listened_ms;
    sqlx::query(
        "INSERT INTO listening_intervals
         (user_id, device_id, attempt_id, recording_id, seq, started_at, ended_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(device_id, attempt_id, seq) DO UPDATE SET started_at = excluded.started_at",
    )
    .bind(key.user)
    .bind(key.device)
    .bind(key.id)
    .bind(key.recording)
    .bind(seq)
    .bind(started_at)
    .bind(ended_at)
    .execute(&mut *database)
    .await?;

    // Both versions end at the same event. Only the difference between their starts changes the totals.
    let previous_start = ended_at - previous_ms;
    let (mut cursor, end, sign) = if started_at <= previous_start {
        (started_at, previous_start, 1)
    } else {
        (previous_start, started_at, -1)
    };
    while cursor < end {
        let day = cursor.div_euclid(DAY_MS);
        let boundary = end.min((day + 1) * DAY_MS);
        adjust_day(
            database,
            key,
            day,
            Delta {
                listened_ms: sign * (boundary - cursor),
                ..Delta::default()
            },
        )
        .await?;
        cursor = boundary;
    }
    Ok(())
}

async fn attempt_counts(
    database: &mut SqliteConnection,
    key: &AttemptKey<'_>,
) -> Result<Option<Counts>, sqlx::Error> {
    sqlx::query_as(
        "SELECT started_at, qualified, quick_skip AS skips, full, replay_of IS NOT NULL AS repeats
         FROM playback_attempts WHERE user_id = ? AND device_id = ? AND attempt_id = ?",
    )
    .bind(key.user)
    .bind(key.device)
    .bind(key.id)
    .fetch_optional(database)
    .await
}

async fn adjust_counts(
    database: &mut SqliteConnection,
    key: &AttemptKey<'_>,
    counts: Counts,
    sign: i64,
) -> Result<(), sqlx::Error> {
    if counts.qualified + counts.skips + counts.full + counts.repeats == 0 {
        return Ok(());
    }
    adjust_day(
        database,
        key,
        counts.started_at.div_euclid(DAY_MS),
        Delta {
            qualified: sign * counts.qualified,
            skips: sign * counts.skips,
            full: sign * counts.full,
            repeats: sign * counts.repeats,
            ..Delta::default()
        },
    )
    .await
}

async fn adjust_day(
    database: &mut SqliteConnection,
    key: &AttemptKey<'_>,
    day: i64,
    delta: Delta,
) -> Result<(), sqlx::Error> {
    let day = day_label(day)?;
    sqlx::query(
        "INSERT INTO listening_daily
         (user_id, day, dimension, bucket, listened_ms, qualified, skips, full, repeats)
         SELECT ?1, ?2, 'recording', ?3,
                coalesce(d.listened_ms, 0) + ?4, coalesce(d.qualified, 0) + ?5,
                coalesce(d.skips, 0) + ?6, coalesce(d.full, 0) + ?7, coalesce(d.repeats, 0) + ?8
         FROM (SELECT 1) LEFT JOIN listening_daily d
           ON d.user_id = ?1 AND d.day = ?2 AND d.dimension = 'recording' AND d.bucket = ?3
         WHERE true
         ON CONFLICT(user_id, day, dimension, bucket) DO UPDATE SET
           listened_ms = excluded.listened_ms, qualified = excluded.qualified, skips = excluded.skips,
           full = excluded.full, repeats = excluded.repeats",
    )
    .bind(key.user).bind(&day).bind(key.recording)
    .bind(delta.listened_ms).bind(delta.qualified).bind(delta.skips).bind(delta.full).bind(delta.repeats)
    .execute(&mut *database).await?;
    // Затронутые сутки помечаются грязными: их заново пересчитывает задача
    // listening_aggregate, поэтому расхождение инкрементальной правки не
    // остаётся в агрегате навсегда (docs/SCHEDULER.md).
    sqlx::query(
        "INSERT INTO listening_dirty_days (user_id, day, marked_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id, day) DO NOTHING",
    )
    .bind(key.user)
    .bind(&day)
    .bind(crate::auth::now_ms().unwrap_or_default())
    .execute(&mut *database)
    .await?;
    sqlx::query(
        "DELETE FROM listening_daily WHERE user_id = ? AND day = ? AND dimension = 'recording' AND bucket = ?
         AND listened_ms = 0 AND qualified = 0 AND skips = 0 AND full = 0 AND repeats = 0",
    )
    .bind(key.user).bind(day).bind(key.recording).execute(database).await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct LegacyEvent {
    user_id: String,
    device_id: String,
    attempt_id: String,
    recording_id: String,
    seq: i64,
    wall_at: i64,
    played_ms: i64,
}

pub(crate) async fn backfill_listening_daily(database: &SqlitePool) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let backfill: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM listening_intervals)
                AND EXISTS(SELECT 1 FROM listening_events)",
    )
    .fetch_one(&mut *transaction)
    .await?;
    if backfill {
        let mut cursor = (String::new(), String::new(), 0_i64);
        let mut previous_ms = 0;
        loop {
            let rows: Vec<LegacyEvent> = sqlx::query_as(
                "SELECT user_id, device_id, attempt_id, recording_id, seq, wall_at,
                        json_extract(payload, '$.played_ms') AS played_ms
                 FROM listening_events WHERE (device_id, attempt_id, seq) > (?, ?, ?)
                 ORDER BY device_id, attempt_id, seq LIMIT 250",
            )
            .bind(&cursor.0)
            .bind(&cursor.1)
            .bind(cursor.2)
            .fetch_all(&mut *transaction)
            .await?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let key = AttemptKey {
                    user: &row.user_id,
                    device: &row.device_id,
                    id: &row.attempt_id,
                    recording: &row.recording_id,
                };
                if cursor.0 != row.device_id || cursor.1 != row.attempt_id {
                    previous_ms = 0;
                    if let Some(counts) = attempt_counts(&mut transaction, &key).await? {
                        adjust_counts(&mut transaction, &key, counts, 1).await?;
                    }
                }
                replace_interval(
                    &mut transaction,
                    &key,
                    row.seq,
                    row.wall_at,
                    0,
                    row.played_ms - previous_ms,
                )
                .await?;
                previous_ms = row.played_ms;
                cursor = (row.device_id, row.attempt_id, row.seq);
            }
        }
    }
    transaction.commit().await
}
