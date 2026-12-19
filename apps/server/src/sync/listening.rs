use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;

use crate::auth::{now_ms, ActiveAccount, AuthFailure};

mod collection_history;
mod daily;
mod history;
mod projection;
mod recent;
mod stats;
pub(crate) use daily::backfill_listening_daily;
pub(super) use history::list_history;
pub(crate) use projection::backfill_playback_attempts;
pub(super) use recent::list_recent;
pub(super) use stats::list_stats;

const MAX_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const CLOCK_TOLERANCE_MS: i64 = 5_000;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Event {
    pub(super) event_id: Uuid,
    attempt_id: Uuid,
    seq: i64,
    recording_id: Uuid,
    occurred_at: String,
    kind: Kind,
    played_ms: i64,
    position_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    ranges: Vec<Range>,
    speed: f64,
    context: Context,
    #[serde(skip_serializing_if = "Option::is_none")]
    replay_of: Option<Uuid>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Start,
    Checkpoint,
    Pause,
    Resume,
    Seek,
    Skip,
    Finish,
    Interrupted,
    Error,
}

impl Kind {
    fn terminal_code(&self) -> Option<&'static str> {
        match self {
            Self::Skip => Some("skip"),
            Self::Finish => Some("finish"),
            Self::Interrupted => Some("interrupted"),
            Self::Error => Some("error"),
            _ => None,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Context {
    kind: ContextKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<Uuid>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ContextKind {
    Track,
    Album,
    Artist,
    Liked,
    Playlist,
    Wave,
    Radio,
    Mix,
    Weekly,
    Thematic,
    Acoustic,
    Queue,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Range {
    start_ms: i64,
    end_ms: i64,
}

impl Event {
    fn validate(&self) -> Result<i64, AuthFailure> {
        let duration = self.duration_ms.unwrap_or(MAX_MS);
        if self.seq <= 0
            || !(1..=MAX_MS).contains(&duration)
            || !(0..=duration).contains(&self.position_ms)
            || !(0..=MAX_MS).contains(&self.played_ms)
            || !(0.25..=4.0).contains(&self.speed)
            || self.replay_of == Some(self.attempt_id)
            || self.ranges.len() > 512
        {
            return Err(AuthFailure::Validation);
        }
        let mut previous_end = 0;
        let mut covered = 0;
        for range in &self.ranges {
            if range.start_ms < previous_end
                || range.end_ms <= range.start_ms
                || range.end_ms > duration
            {
                return Err(AuthFailure::Validation);
            }
            covered += range.end_ms - range.start_ms;
            previous_end = range.end_ms;
        }
        // A cumulative range may include intervals played at earlier speeds.
        if (self.played_ms == 0 && covered != 0) || covered > self.played_ms * 4 + 250 {
            return Err(AuthFailure::Validation);
        }
        let occurred_at = OffsetDateTime::parse(&self.occurred_at, &Rfc3339)
            .map_err(|_| AuthFailure::Validation)?;
        i64::try_from(occurred_at.unix_timestamp_nanos().div_euclid(1_000_000))
            .map_err(|_| AuthFailure::Validation)
    }
}

#[derive(sqlx::FromRow)]
struct Neighbor {
    seq: i64,
    recording_id: String,
    wall_at: i64,
    played_ms: i64,
    terminal: bool,
}

pub(super) async fn apply(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    event: Event,
) -> Result<bool, AuthFailure> {
    let wall_at = event.validate()?;
    let event_id = event.event_id.to_string();
    let attempt = event.attempt_id.to_string();
    let recording = event.recording_id.to_string();
    let payload = serde_json::to_string(&event).map_err(|_| AuthFailure::Unavailable)?;
    let previous: Option<String> = sqlx::query_scalar(
        "SELECT payload FROM listening_events WHERE user_id = ? AND device_id = ? AND event_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&event_id)
    .fetch_optional(&mut *database)
    .await?;
    if let Some(previous) = previous {
        return if previous == payload {
            Ok(true)
        } else {
            Err(AuthFailure::Conflict)
        };
    }

    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM recordings WHERE id = ?)")
        .bind(&recording)
        .fetch_one(&mut *database)
        .await?;
    if !exists {
        return Err(AuthFailure::TrackNotFound);
    }
    let neighbors: Vec<Neighbor> = sqlx::query_as(
        "SELECT seq, recording_id, wall_at, json_extract(payload, '$.played_ms') AS played_ms,
                json_extract(payload, '$.kind') IN ('skip', 'finish', 'interrupted', 'error') AS terminal
         FROM listening_events WHERE user_id = ?1 AND device_id = ?2 AND attempt_id = ?3
           AND seq IN (
             (SELECT max(seq) FROM listening_events WHERE device_id = ?2 AND attempt_id = ?3 AND seq <= ?4),
             (SELECT min(seq) FROM listening_events WHERE device_id = ?2 AND attempt_id = ?3 AND seq > ?4)
           )",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&attempt)
    .bind(event.seq)
    .fetch_all(&mut *database)
    .await?;
    for neighbor in &neighbors {
        if neighbor.seq == event.seq || neighbor.recording_id != recording {
            return Err(AuthFailure::SyncConflict);
        }
        let (terminal, played, elapsed) = if neighbor.seq < event.seq {
            (
                neighbor.terminal,
                event.played_ms - neighbor.played_ms,
                wall_at - neighbor.wall_at,
            )
        } else {
            (
                event.kind.terminal_code().is_some(),
                neighbor.played_ms - event.played_ms,
                neighbor.wall_at - wall_at,
            )
        };
        if terminal {
            return Err(AuthFailure::SyncConflict);
        }
        // The sequence still governs when the device wall clock has moved backwards.
        if played < 0 || (elapsed >= 0 && played > elapsed + CLOCK_TOLERANCE_MS) {
            return Err(AuthFailure::Validation);
        }
    }

    sqlx::query(
        "INSERT INTO listening_events
         (device_id, event_id, user_id, attempt_id, recording_id, seq, wall_at, received_at, payload)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&account.device_id)
    .bind(event_id)
    .bind(&account.user_id)
    .bind(attempt)
    .bind(recording)
    .bind(event.seq)
    .bind(wall_at)
    .bind(now_ms().ok_or(AuthFailure::Unavailable)?)
    .bind(payload)
    .execute(&mut *database)
    .await?;
    daily::apply(
        database,
        &account.user_id,
        &account.device_id,
        &event,
        wall_at,
        &neighbors,
    )
    .await?;
    Ok(false)
}
