use std::collections::BTreeMap;

use super::*;
use crate::auth::{iso_time, now_ms};

const DAY_MS: i64 = 86_400_000;
const SHORT_DAYS: i64 = 90;
const LONG_DAYS: i64 = 365;

#[derive(Serialize)]
struct Profile {
    config_version: &'static str,
    calculated_at: String,
    short: Horizon,
    long: Horizon,
}

#[derive(Serialize)]
struct Horizon {
    recordings: Vec<WeightedEntity>,
    artists: Vec<WeightedEntity>,
}

#[derive(Serialize)]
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

pub(super) async fn get_profile(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let likes: Vec<String> = sqlx::query_scalar(
        "SELECT entity_id FROM likes WHERE user_id = ? AND active = 1 ORDER BY entity_id",
    )
    .bind(&account.user_id)
    .fetch_all(&mut *transaction)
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
    .bind(&account.user_id)
    .bind(now - LONG_DAYS * DAY_MS)
    .bind(now)
    .fetch_all(&mut *transaction)
    .await?;
    let mut artists_by_recording: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (recording, artist) in credits {
        artists_by_recording
            .entry(recording)
            .or_default()
            .push(artist);
    }

    let short = read_signals(
        &mut transaction,
        &account.user_id,
        now - SHORT_DAYS * DAY_MS,
        now,
    )
    .await?;
    let long = read_signals(
        &mut transaction,
        &account.user_id,
        now - LONG_DAYS * DAY_MS,
        now,
    )
    .await?;
    transaction.commit().await?;
    let day = now.div_euclid(DAY_MS);
    let profile = Profile {
        config_version: "listening-v1",
        calculated_at: iso_time(now)?,
        short: build_horizon(short, day, 14.0, &likes, &artists_by_recording),
        long: build_horizon(long, day, 90.0, &likes, &artists_by_recording),
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(profile)).into_response())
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
