use std::collections::BTreeMap;

use super::*;
use crate::auth::{iso_time, now_ms};

mod jobs;
pub use jobs::run_taste_refresh;

const DAY_MS: i64 = 86_400_000;
const SHORT_DAYS: i64 = 90;
const LONG_DAYS: i64 = 365;
const CONFIG_VERSION: &str = "listening-v1";

#[derive(Serialize)]
struct Profile {
    version: i64,
    source_watermark: i64,
    config_version: &'static str,
    calculated_at: String,
    #[serde(flatten)]
    horizons: Horizons,
}

#[derive(Deserialize, Serialize)]
struct Horizons {
    short: Horizon,
    long: Horizon,
}

#[derive(Deserialize, Serialize)]
struct Horizon {
    recordings: Vec<WeightedEntity>,
    artists: Vec<WeightedEntity>,
}

#[derive(Deserialize, Serialize)]
struct WeightedEntity {
    id: String,
    weight: f64,
    negative: f64,
}

#[derive(Default)]
struct Mass {
    positive: f64,
    negative: f64,
}

#[derive(sqlx::FromRow)]
struct DailySignal {
    recording_id: String,
    day: i64,
    listened_ms: i64,
    qualified: i64,
    full: i64,
    replays: i64,
    quick_skips: i64,
}

#[derive(sqlx::FromRow)]
struct Snapshot {
    version: i64,
    source_watermark: i64,
    updated_at: i64,
    profile: String,
}

impl Snapshot {
    fn response(self) -> Result<Profile, AuthFailure> {
        Ok(Profile {
            version: self.version,
            source_watermark: self.source_watermark,
            config_version: CONFIG_VERSION,
            calculated_at: iso_time(self.updated_at)?,
            horizons: serde_json::from_str(&self.profile).map_err(|_| AuthFailure::Unavailable)?,
        })
    }
}

#[derive(PartialEq, Eq, sqlx::FromRow)]
struct Sources {
    watermark: i64,
    credits: i64,
}

pub(super) async fn get_profile(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let sources = read_sources(&mut transaction, &account.user_id).await?;
    let snapshot = fresh_snapshot(&mut transaction, &account.user_id, now, &sources).await?;
    transaction.commit().await?;
    let snapshot = match snapshot {
        Some(snapshot) => snapshot,
        None => refresh(&sync.database, &headers).await?,
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(snapshot.response()?),
    )
        .into_response())
}

async fn read_sources(database: &mut SqliteConnection, user: &str) -> Result<Sources, sqlx::Error> {
    sqlx::query_as(
        "SELECT coalesce((SELECT revision FROM listening_stats_revisions WHERE user_id = ?1), 0)
              + coalesce((SELECT revision FROM taste_like_revisions WHERE user_id = ?1), 0) AS watermark,
                revision AS credits
         FROM listening_credit_revision WHERE singleton = 1",
    )
    .bind(user)
    .fetch_one(database)
    .await
}

async fn fresh_snapshot(
    database: &mut SqliteConnection,
    user: &str,
    now: i64,
    sources: &Sources,
) -> Result<Option<Snapshot>, sqlx::Error> {
    sqlx::query_as(
        "SELECT version, source_watermark, updated_at, profile FROM taste_profiles
         WHERE user_id = ?1 AND source_watermark = ?2 AND credit_revision = ?3 AND config_version = ?4
           AND updated_at <= ?5 AND valid_until > ?5",
    )
    .bind(user).bind(sources.watermark).bind(sources.credits).bind(CONFIG_VERSION).bind(now)
    .fetch_optional(database).await
}

async fn refresh(database: &SqlitePool, headers: &HeaderMap) -> Result<Snapshot, AuthFailure> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    // Another request may have refreshed the profile before we acquired the write lock.
    let account = require_active(&mut *transaction, headers).await?;
    let user = &account.user_id;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let sources = read_sources(&mut transaction, user).await?;
    if let Some(snapshot) = fresh_snapshot(&mut transaction, user, now, &sources).await? {
        transaction.commit().await?;
        return Ok(snapshot);
    }
    let profile = calculate(&mut transaction, user, now).await?;
    let valid_until = valid_until(&mut transaction, user, now).await?;
    let snapshot =
        save_snapshot(&mut transaction, user, &sources, now, valid_until, profile).await?;
    transaction.commit().await?;
    Ok(snapshot)
}

async fn save_snapshot(
    database: &mut SqliteConnection,
    user: &str,
    sources: &Sources,
    now: i64,
    valid_until: i64,
    profile: Horizons,
) -> Result<Snapshot, sqlx::Error> {
    let payload =
        serde_json::to_string(&profile).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    sqlx::query_as(
        "INSERT INTO taste_profiles
           (user_id, version, source_watermark, credit_revision, config_version, profile, updated_at, valid_until)
         VALUES (?, 1, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(user_id) DO UPDATE SET version = version + 1,
           source_watermark = excluded.source_watermark, credit_revision = excluded.credit_revision,
           config_version = excluded.config_version, profile = excluded.profile,
           updated_at = excluded.updated_at, valid_until = excluded.valid_until
         RETURNING version, source_watermark, updated_at, profile",
    )
    .bind(user).bind(sources.watermark).bind(sources.credits).bind(CONFIG_VERSION)
    .bind(payload).bind(now).bind(valid_until).fetch_one(database).await
}

async fn valid_until(
    database: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<i64, sqlx::Error> {
    // The upper bound is exclusive and the lower bound is inclusive at millisecond precision.
    sqlx::query_scalar(
        "SELECT min(?2,
            coalesce((SELECT min(started_at) + 1 FROM playback_attempts WHERE user_id = ?1 AND started_at >= ?3), ?2),
            coalesce((SELECT min(started_at) + ?4 + 1 FROM playback_attempts
                      WHERE user_id = ?1 AND started_at >= ?3 - ?4 AND started_at < ?3), ?2),
            coalesce((SELECT min(started_at) + ?5 + 1 FROM playback_attempts
                      WHERE user_id = ?1 AND started_at >= ?3 - ?5 AND started_at < ?3), ?2))",
    )
    .bind(user).bind((now.div_euclid(DAY_MS) + 1) * DAY_MS).bind(now)
    .bind(SHORT_DAYS * DAY_MS).bind(LONG_DAYS * DAY_MS)
    .fetch_one(database).await
}

async fn calculate(
    database: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<Horizons, sqlx::Error> {
    Ok(read_inputs(database, user, now).await?.build(now))
}

struct Inputs {
    likes: Vec<String>,
    artists_by_recording: BTreeMap<String, Vec<String>>,
    short: Vec<DailySignal>,
    long: Vec<DailySignal>,
}

async fn read_inputs(
    database: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<Inputs, sqlx::Error> {
    let likes: Vec<String> = sqlx::query_scalar(
        "SELECT entity_id FROM likes WHERE user_id = ? AND active = 1 ORDER BY entity_id",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?;
    let credits: Vec<(String, String)> = sqlx::query_as(
        "WITH own_recordings AS (
             SELECT recording_id FROM playback_attempts WHERE user_id = ?1 AND started_at >= ?2 AND started_at < ?3
             UNION
             SELECT entity_id FROM likes WHERE user_id = ?1 AND active = 1
         )
         SELECT DISTINCT c.recording_id, c.artist_id
         FROM own_recordings r JOIN recording_credits c ON c.recording_id = r.recording_id
         WHERE c.role = 'credited' ORDER BY c.recording_id, c.artist_id",
    )
    .bind(user)
    .bind(now - LONG_DAYS * DAY_MS)
    .bind(now)
    .fetch_all(&mut *database)
    .await?;
    let mut artists_by_recording: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (recording, artist) in credits {
        artists_by_recording
            .entry(recording)
            .or_default()
            .push(artist);
    }

    let short = read_signals(database, user, now - SHORT_DAYS * DAY_MS, now).await?;
    let long = read_signals(database, user, now - LONG_DAYS * DAY_MS, now).await?;
    Ok(Inputs {
        likes,
        artists_by_recording,
        short,
        long,
    })
}

impl Inputs {
    fn build(self, now: i64) -> Horizons {
        let day = now.div_euclid(DAY_MS);
        Horizons {
            short: build_horizon(
                self.short,
                day,
                14.0,
                &self.likes,
                &self.artists_by_recording,
            ),
            long: build_horizon(
                self.long,
                day,
                90.0,
                &self.likes,
                &self.artists_by_recording,
            ),
        }
    }
}

async fn read_signals(
    database: &mut SqliteConnection,
    user: &str,
    from: i64,
    to: i64,
) -> Result<Vec<DailySignal>, sqlx::Error> {
    sqlx::query_as(
        "SELECT recording_id, started_at / ?4 - (started_at % ?4 < 0) AS day,
                sum(CASE WHEN terminal IS NOT 'skip' THEN listened_ms ELSE 0 END) AS listened_ms,
                sum(terminal IS NOT 'skip' AND qualified) AS qualified,
                sum(terminal IS NOT 'skip' AND full) AS full,
                sum(terminal IS NOT 'skip' AND replay_of IS NOT NULL) AS replays,
                sum(quick_skip) AS quick_skips
         FROM playback_attempts WHERE user_id = ?1 AND started_at >= ?2 AND started_at < ?3
         GROUP BY recording_id, day ORDER BY recording_id, day",
    )
    .bind(user)
    .bind(from)
    .bind(to)
    .bind(DAY_MS)
    .fetch_all(database)
    .await
}

fn build_horizon(
    days: Vec<DailySignal>,
    today: i64,
    half_life_days: f64,
    likes: &[String],
    artists_by_recording: &BTreeMap<String, Vec<String>>,
) -> Horizon {
    let mut recordings: BTreeMap<String, Mass> = BTreeMap::new();
    for signal in days {
        let decay = 2_f64.powf(-((today - signal.day) as f64) / half_life_days);
        let positive = (0.6 * signal.qualified as f64
            + 0.4 * signal.full as f64
            + 0.2 * signal.replays as f64
            + (signal.listened_ms as f64 / 180_000.0).min(1.0))
        .min(3.0);
        let negative = (0.8 * signal.quick_skips as f64).min(2.0);
        if positive > 0.0 || negative > 0.0 {
            let mass = recordings.entry(signal.recording_id).or_default();
            mass.positive += positive * decay;
            mass.negative += negative * decay;
        }
    }
    for recording in likes {
        recordings.entry(recording.clone()).or_default().positive += 2.0;
    }

    let mut artists: BTreeMap<String, Mass> = BTreeMap::new();
    for (recording, mass) in &recordings {
        if let Some(credits) = artists_by_recording.get(recording) {
            let count = credits.len() as f64;
            for artist in credits {
                let artist = artists.entry(artist.clone()).or_default();
                artist.positive += mass.positive / count;
                artist.negative += mass.negative / count;
            }
        }
    }
    Horizon {
        recordings: normalize(recordings),
        artists: normalize(artists),
    }
}

fn normalize(masses: BTreeMap<String, Mass>) -> Vec<WeightedEntity> {
    let total: f64 = masses.values().map(|mass| mass.positive).sum();
    let mut entities: Vec<_> = masses
        .into_iter()
        .map(|(id, mass)| WeightedEntity {
            id,
            weight: if total > 0.0 {
                mass.positive / total
            } else {
                0.0
            },
            negative: -(-mass.negative / 3.0).exp_m1(),
        })
        .collect();
    entities.sort_by(|left, right| {
        right
            .weight
            .total_cmp(&left.weight)
            .then_with(|| left.id.cmp(&right.id))
    });
    entities
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open_database;

    #[tokio::test]
    async fn snapshot_expires_when_utc_day_or_window_membership_changes() {
        let directory = tempfile::tempdir().unwrap();
        let database = open_database(&directory.path().join("taste.sqlite"))
            .await
            .unwrap();
        let mut connection = database.acquire().await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO users VALUES ('owner', 'Owner', 'owner', 'fixture', 'user', 'active', 1, 0, 0);
             INSERT INTO devices (id,user_id,name,platform,last_seen) VALUES ('device','owner','Test','windows',0);
             INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             VALUES ('track','Track','track','original',0,1);",
        ).execute(&mut *connection).await.unwrap();
        let now = 1_767_268_800_000_i64;
        assert_eq!(
            valid_until(&mut connection, "owner", now).await.unwrap(),
            now + DAY_MS / 2
        );

        for (attempt, started_at, expiry) in [
            ("future", now + 5, now + 6),
            ("short", now - SHORT_DAYS * DAY_MS + 2, now + 3),
            ("long", now - LONG_DAYS * DAY_MS + 1, now + 2),
        ] {
            sqlx::query(
                "INSERT INTO playback_attempts
                 (device_id, attempt_id, user_id, recording_id, first_seq, started_at,
                  listened_ms, unique_ms, union_ranges, context)
                 VALUES ('device', ?, 'owner', 'track', 1, ?, 0, 0, '[]', '{\"kind\":\"track\"}')",
            )
            .bind(attempt)
            .bind(started_at)
            .execute(&mut *connection)
            .await
            .unwrap();
            assert_eq!(
                valid_until(&mut connection, "owner", now).await.unwrap(),
                expiry
            );
        }

        sqlx::query(
            "INSERT INTO taste_profiles
             VALUES ('owner', 1, 0, 0, ?, '{}', ?, ?)",
        )
        .bind(CONFIG_VERSION)
        .bind(now)
        .bind(now + 2)
        .execute(&mut *connection)
        .await
        .unwrap();
        let sources = read_sources(&mut connection, "owner").await.unwrap();
        for (time, fresh) in [
            (now - 1, false),
            (now, true),
            (now + 1, true),
            (now + 2, false),
        ] {
            assert_eq!(
                fresh_snapshot(&mut connection, "owner", time, &sources)
                    .await
                    .unwrap()
                    .is_some(),
                fresh
            );
        }
    }
}
