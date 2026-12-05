use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant},
};

use serde::Serialize;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;

use super::PlaybackState;

const CHECKPOINT: Duration = Duration::from_secs(15);
const POSITION_TOLERANCE_MS: u64 = 250;

#[derive(Clone)]
pub(super) struct Target {
    pub(super) path: PathBuf,
    pub(super) device: Uuid,
    pub(super) recording: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Start,
    Checkpoint,
    Pause,
    Resume,
    Seek,
    Finish,
    Interrupted,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Range {
    start_ms: u64,
    end_ms: u64,
}

#[derive(Serialize)]
pub(super) struct Event {
    event_id: Uuid,
    attempt_id: Uuid,
    recording_id: Uuid,
    seq: u64,
    kind: Kind,
    played_ms: u64,
    position_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    ranges: Vec<Range>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replay_of: Option<Uuid>,
    speed: u8,
    context: Context,
    #[serde(skip)]
    wall_at: OffsetDateTime,
}

#[derive(Serialize)]
struct Context {
    kind: &'static str,
}

struct Attempt {
    id: Uuid,
    seq: u64,
    played_ms: u64,
    ranges: Vec<Range>,
    last_event: Instant,
    flowing: bool,
}

pub(super) struct Meter {
    recording: Uuid,
    attempt: Option<Attempt>,
    replay_of: Option<Uuid>,
    anchor: Option<(Instant, u64)>,
    seek_pending: bool,
    position_ms: u64,
    duration_ms: Option<u64>,
}

impl Meter {
    pub(super) fn new(recording: Uuid) -> Self {
        Self {
            recording,
            attempt: None,
            replay_of: None,
            anchor: None,
            seek_pending: false,
            position_ms: 0,
            duration_ms: None,
        }
    }

    pub(super) fn seek(&mut self) {
        self.anchor = None;
        if let Some(attempt) = &mut self.attempt {
            self.seek_pending = true;
            attempt.flowing = false;
        }
    }

    pub(super) fn reset_clock(&mut self) {
        self.anchor = None;
    }

    pub(super) fn observe(
        &mut self,
        now: Instant,
        position_ms: u64,
        duration_ms: Option<u64>,
        state: PlaybackState,
        seeking: bool,
    ) -> Vec<Event> {
        if seeking && !matches!(state, PlaybackState::Ended | PlaybackState::Error) {
            self.seek();
            return Vec::new();
        }
        let terminal = match state {
            PlaybackState::Ended => Some(Kind::Finish),
            PlaybackState::Error => Some(Kind::Error),
            _ => None,
        };
        if state != PlaybackState::Error {
            self.position_ms = duration_ms.map_or(position_ms, |end| position_ms.min(end));
            self.duration_ms = duration_ms.or(self.duration_ms);
        }
        let playing = state == PlaybackState::Playing;
        let start = self.anchor.take();
        self.anchor = playing.then_some((now, self.position_ms));

        let mut events = Vec::new();
        if std::mem::take(&mut self.seek_pending) && terminal.is_none() {
            events.extend(self.emit(Kind::Seek, now));
        }
        if playing || state == PlaybackState::Ended {
            if let Some((from, played_ms)) = start.and_then(|(then, from)| {
                let delta = self.position_ms.checked_sub(from)?;
                let elapsed = now.saturating_duration_since(then).as_millis() as u64;
                // Treat a discontinuity in the media clock as a new anchor.
                (elapsed > 0 && delta > 0 && delta <= elapsed + POSITION_TOLERANCE_MS)
                    .then_some((from, delta.min(elapsed)))
            }) {
                let attempt = self.attempt.get_or_insert_with(|| Attempt {
                    id: Uuid::new_v4(),
                    seq: 0,
                    played_ms: 0,
                    ranges: Vec::new(),
                    last_event: now,
                    flowing: false,
                });
                let transition = if attempt.seq == 0 {
                    Some(Kind::Start)
                } else if !attempt.flowing {
                    Some(Kind::Resume)
                } else if now.duration_since(attempt.last_event) >= CHECKPOINT {
                    Some(Kind::Checkpoint)
                } else {
                    None
                };
                attempt.played_ms += played_ms;
                attempt.flowing = true;
                add_range(&mut attempt.ranges, from, self.position_ms);
                if let Some(kind) = transition {
                    events.extend(self.emit(kind, now));
                }
            }
        }
        if let Some(kind) = terminal {
            events.extend(self.end(kind, now));
        } else if !playing {
            if let Some(attempt) = self.attempt.as_mut().filter(|attempt| attempt.flowing) {
                attempt.flowing = false;
                events.extend(self.emit(Kind::Pause, now));
            }
        }
        events
    }

    pub(super) fn interrupt(&mut self, now: Instant) -> Option<Event> {
        self.end(Kind::Interrupted, now)
    }

    pub(super) fn checkpoint(&mut self, now: Instant) -> Option<Event> {
        self.emit(Kind::Checkpoint, now)
    }

    fn end(&mut self, kind: Kind, now: Instant) -> Option<Event> {
        let event = self.emit(kind, now)?;
        self.attempt = None;
        self.replay_of = (kind == Kind::Finish).then_some(event.attempt_id);
        Some(event)
    }

    fn emit(&mut self, kind: Kind, now: Instant) -> Option<Event> {
        let attempt = self.attempt.as_mut()?;
        attempt.seq += 1;
        attempt.last_event = now;
        Some(Event {
            event_id: Uuid::new_v4(),
            attempt_id: attempt.id,
            recording_id: self.recording,
            seq: attempt.seq,
            kind,
            played_ms: attempt.played_ms,
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            ranges: attempt.ranges.clone(),
            replay_of: self.replay_of,
            speed: 1,
            context: Context { kind: "track" },
            wall_at: OffsetDateTime::now_utc(),
        })
    }
}

fn add_range(ranges: &mut Vec<Range>, start_ms: u64, end_ms: u64) {
    let first = ranges.partition_point(|range| range.end_ms < start_ms);
    let last = ranges.partition_point(|range| range.start_ms <= end_ms);
    let merged = if first < last {
        Range {
            start_ms: start_ms.min(ranges[first].start_ms),
            end_ms: end_ms.max(ranges[last - 1].end_ms),
        }
    } else {
        Range { start_ms, end_ms }
    };
    ranges.splice(first..last, [merged]);
}

#[derive(Default)]
pub(super) struct Journal {
    pending: VecDeque<(Target, Event)>,
    retry_at: Option<Instant>,
}

impl Journal {
    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn append(&mut self, target: &Target, events: impl IntoIterator<Item = Event>) {
        self.pending
            .extend(events.into_iter().map(|event| (target.clone(), event)));
    }

    pub(super) async fn flush(&mut self) {
        if self.retry_at.is_some_and(|retry| Instant::now() < retry) {
            return;
        }
        while let Some((target, event)) = self.pending.front() {
            if save(target, event).await.is_err() {
                if self.retry_at.is_none() {
                    eprintln!("PLAYBACK_JOURNAL_STORAGE_UNAVAILABLE");
                }
                self.retry_at = Some(Instant::now() + Duration::from_secs(5));
                return;
            }
            self.pending.pop_front();
        }
        self.retry_at = None;
    }
}

async fn save(target: &Target, event: &Event) -> Result<(), ()> {
    let mut payload = serde_json::to_value(event).map_err(|_| ())?;
    payload["occurred_at"] = event.wall_at.format(&Rfc3339).map_err(|_| ())?.into();
    // The local audio profile has already migrated the database.
    let mut database = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(&target.path)
            .busy_timeout(Duration::from_millis(100)),
    )
    .await
    .map_err(|_| ())?;
    sqlx::query(
        "INSERT INTO playback_journal (event_id, attempt_id, device_id, seq, payload, wall_at)
         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(event_id) DO NOTHING",
    )
    .bind(event.event_id.to_string())
    .bind(event.attempt_id.to_string())
    .bind(target.device.to_string())
    .bind(event.seq as i64)
    .bind(payload.to_string())
    .bind((event.wall_at.unix_timestamp_nanos() / 1_000_000) as i64)
    .execute(&mut database)
    .await
    .map_err(|_| ())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::sync_snapshot::open_database;

    #[test]
    fn counts_audible_time_and_merges_replayed_ranges() {
        let start = Instant::now();
        let mut meter = Meter::new(Uuid::new_v4());
        let mut events = Vec::new();
        let mut observe = |ms, position, state| {
            events.extend(meter.observe(
                start + Duration::from_millis(ms),
                position,
                Some(100_000),
                state,
                false,
            ));
        };
        observe(0, 0, PlaybackState::Playing);
        observe(30_000, 30_000, PlaybackState::Playing);
        observe(31_000, 30_000, PlaybackState::Loading);
        observe(39_000, 10_000, PlaybackState::Paused);
        observe(40_000, 10_000, PlaybackState::Playing);
        observe(55_000, 25_000, PlaybackState::Playing);
        observe(56_000, 25_000, PlaybackState::Paused);
        observe(65_000, 85_000, PlaybackState::Playing);
        observe(75_000, 95_000, PlaybackState::Playing);
        observe(76_000, 95_000, PlaybackState::Ended);

        assert_eq!(events[0].kind, Kind::Start);
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == Kind::Pause)
                .count(),
            2
        );
        let finish = events.last().unwrap();
        assert_eq!(finish.kind, Kind::Finish);
        assert_eq!(finish.played_ms, 55_000);
        assert_eq!(
            finish.ranges,
            [
                Range {
                    start_ms: 0,
                    end_ms: 30_000
                },
                Range {
                    start_ms: 85_000,
                    end_ms: 95_000
                }
            ]
        );
        assert!(events.windows(2).all(|pair| pair[0].seq + 1 == pair[1].seq));
    }

    #[test]
    fn seek_discards_the_jump_and_replay_starts_a_new_attempt() {
        let start = Instant::now();
        let mut meter = Meter::new(Uuid::new_v4());
        let mut observe = |ms, position, state, seeking| {
            meter.observe(
                start + Duration::from_millis(ms),
                position,
                Some(1000),
                state,
                seeking,
            )
        };
        assert!(observe(0, 0, PlaybackState::Playing, false).is_empty());
        let first = observe(100, 100, PlaybackState::Playing, false);
        assert!(observe(200, 200, PlaybackState::Playing, true).is_empty());
        let seek = observe(300, 900, PlaybackState::Playing, false);
        assert_eq!(seek[0].kind, Kind::Seek);
        assert_eq!(seek[0].played_ms, 100);
        let finish = observe(400, 1000, PlaybackState::Ended, false);
        assert_eq!(finish[0].played_ms, 200);
        assert_eq!(
            finish[0].ranges[1],
            Range {
                start_ms: 900,
                end_ms: 1000
            }
        );
        assert!(observe(500, 0, PlaybackState::Playing, false).is_empty());
        let replay = observe(600, 100, PlaybackState::Playing, false);
        assert_eq!(replay[0].kind, Kind::Start);
        assert_eq!(replay[0].replay_of, Some(first[0].attempt_id));
        assert_ne!(replay[0].attempt_id, first[0].attempt_id);
    }

    #[tokio::test]
    async fn journal_survives_reopen_and_repeating_an_event() {
        let dir = tempfile::tempdir().unwrap();
        let device = Uuid::new_v4();
        let target = Target {
            path: dir.path().join("profile.sqlite"),
            device,
            recording: Uuid::new_v4(),
        };
        drop(open_database(&target.path).await.unwrap());
        let start = Instant::now();
        let mut meter = Meter::new(target.recording);
        meter.observe(start, 0, None, PlaybackState::Playing, false);
        let mut events = meter.observe(
            start + Duration::from_secs(16),
            16_000,
            None,
            PlaybackState::Playing,
            false,
        );
        events.extend(meter.observe(
            start + Duration::from_secs(32),
            32_000,
            None,
            PlaybackState::Playing,
            false,
        ));
        assert_eq!(events.last().unwrap().kind, Kind::Checkpoint);
        for event in &events {
            save(&target, event).await.unwrap();
            save(&target, event).await.unwrap();
        }
        let mut database = open_database(&target.path).await.unwrap();
        let saved: Vec<(String, i64, bool, i64)> = sqlx::query_as(
            "SELECT device_id, seq, pending, json_extract(payload, '$.played_ms') FROM playback_journal ORDER BY seq",
        ).fetch_all(&mut database).await.unwrap();
        assert_eq!(
            saved,
            [
                (device.to_string(), 1, true, 16_000),
                (device.to_string(), 2, true, 32_000)
            ]
        );
        let path = dir.path().join("other-profile.sqlite");
        let mut other = open_database(&path).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM playback_journal")
            .fetch_one(&mut other)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn a_failed_write_retries_the_same_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let target = Target {
            path: dir.path().join("profile.sqlite"),
            device: Uuid::new_v4(),
            recording: Uuid::new_v4(),
        };
        let mut database = open_database(&target.path).await.unwrap();
        let start = Instant::now();
        let mut meter = Meter::new(target.recording);
        meter.observe(start, 0, None, PlaybackState::Playing, false);
        let now = start + Duration::from_secs(1);
        let mut journal = Journal::default();
        journal.append(
            &target,
            meter.observe(now, 1000, None, PlaybackState::Playing, false),
        );
        journal.flush().await;
        sqlx::query(
            "CREATE TRIGGER reject_journal_write BEFORE INSERT ON playback_journal
            BEGIN SELECT RAISE(ABORT, 'fixture'); END",
        )
        .execute(&mut database)
        .await
        .unwrap();
        let checkpoint = meter.checkpoint(now).unwrap();
        let event_id = checkpoint.event_id.to_string();
        journal.append(&target, [checkpoint]);
        journal.flush().await;
        assert!(journal.has_pending());
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM playback_journal")
            .fetch_one(&mut database)
            .await
            .unwrap();
        assert_eq!(count, 1);
        sqlx::query("DROP TRIGGER reject_journal_write")
            .execute(&mut database)
            .await
            .unwrap();
        journal.retry_at = Some(Instant::now());
        journal.flush().await;
        assert!(!journal.has_pending());
        let saved: String =
            sqlx::query_scalar("SELECT event_id FROM playback_journal WHERE seq = 2")
                .fetch_one(&mut database)
                .await
                .unwrap();
        assert_eq!(saved, event_id);
    }
}
