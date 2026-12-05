use sqlx::{SqliteConnection, SqlitePool};

use super::{Event, Range};

pub(super) async fn apply(
    database: &mut SqliteConnection,
    user: &str,
    device: &str,
    event: &Event,
    wall_at: i64,
) -> Result<(), sqlx::Error> {
    let attempt = event.attempt_id.to_string();
    let previous: Option<(String, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT union_ranges, duration_seq, duration_ms FROM playback_attempts
         WHERE user_id = ? AND device_id = ? AND attempt_id = ?",
    )
    .bind(user)
    .bind(device)
    .bind(&attempt)
    .fetch_optional(&mut *database)
    .await?;
    let (mut ranges, mut duration_seq, mut duration_ms) = match previous {
        Some((ranges, seq, duration)) => (decode::<Vec<Range>>(&ranges)?, seq, duration),
        None => (Vec::new(), None, None),
    };
    if let Some(duration) = event.duration_ms {
        if duration_seq.is_none_or(|seq| event.seq > seq) {
            duration_seq = Some(event.seq);
            duration_ms = Some(duration);
        }
    }

    ranges.extend_from_slice(&event.ranges);
    ranges.sort_by_key(|range| range.start_ms);
    let mut union: Vec<Range> = Vec::new();
    for range in ranges {
        match union.last_mut() {
            Some(last) if range.start_ms <= last.end_ms => {
                last.end_ms = last.end_ms.max(range.end_ms);
            }
            _ => union.push(range),
        }
    }
    let unique_ms: i64 = union
        .iter()
        .map(|range| (range.end_ms.min(duration_ms.unwrap_or(i64::MAX)) - range.start_ms).max(0))
        .sum();
    let terminal = event.kind.terminal_code();
    sqlx::query(
        "INSERT INTO playback_attempts
         (device_id, attempt_id, user_id, recording_id, first_seq, started_at, ended_at, listened_ms,
          duration_seq, duration_ms, unique_ms, union_ranges, context, terminal, replay_of)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (device_id, attempt_id) DO UPDATE SET
           started_at = CASE WHEN excluded.first_seq < first_seq THEN excluded.started_at ELSE started_at END,
           context = CASE WHEN excluded.first_seq < first_seq THEN excluded.context ELSE context END,
           replay_of = CASE WHEN excluded.first_seq < first_seq THEN excluded.replay_of ELSE replay_of END,
           first_seq = min(first_seq, excluded.first_seq),
           ended_at = coalesce(excluded.ended_at, ended_at),
           terminal = coalesce(excluded.terminal, terminal),
           listened_ms = max(listened_ms, excluded.listened_ms),
           duration_seq = excluded.duration_seq,
           duration_ms = excluded.duration_ms,
           unique_ms = excluded.unique_ms,
           union_ranges = excluded.union_ranges",
    )
    .bind(device)
    .bind(attempt)
    .bind(user)
    .bind(event.recording_id.to_string())
    .bind(event.seq)
    .bind(wall_at)
    .bind(terminal.map(|_| wall_at))
    .bind(event.played_ms)
    .bind(duration_seq)
    .bind(duration_ms)
    .bind(unique_ms)
    .bind(serde_json::to_string(&union).map_err(|error| sqlx::Error::Encode(Box::new(error)))?)
    .bind(serde_json::to_string(&event.context).map_err(|error| sqlx::Error::Encode(Box::new(error)))?)
    .bind(terminal)
    .bind(event.replay_of.map(|id| id.to_string()))
    .execute(database)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct LegacyEvent {
    device_id: String,
    user_id: String,
    attempt_id: String,
    seq: i64,
    wall_at: i64,
    payload: String,
}

pub(crate) async fn backfill_playback_attempts(database: &SqlitePool) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    // Live writes always save the event and its attempt together. An empty
    // projection with existing events identifies an upgrade or an incomplete backfill.
    let backfill: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM playback_attempts)
                AND EXISTS(SELECT 1 FROM listening_events)",
    )
    .fetch_one(&mut *transaction)
    .await?;
    if backfill {
        let mut cursor = (String::new(), String::new(), 0_i64);
        loop {
            let rows: Vec<LegacyEvent> = sqlx::query_as(
                "SELECT device_id, user_id, attempt_id, seq, wall_at, payload FROM listening_events
                 WHERE (device_id, attempt_id, seq) > (?, ?, ?)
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
                let event = decode::<Event>(&row.payload)?;
                apply(
                    &mut transaction,
                    &row.user_id,
                    &row.device_id,
                    &event,
                    row.wall_at,
                )
                .await?;
                cursor = (row.device_id, row.attempt_id, row.seq);
            }
        }
    }
    transaction.commit().await
}

fn decode<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, sqlx::Error> {
    serde_json::from_str(json).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}
