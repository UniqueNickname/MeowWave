use std::collections::BTreeMap;

use super::*;
use crate::auth::{iso_time, now_ms};

mod artist_feedback;
mod clusters;
mod feedback;
mod inputs;
mod jobs;
pub(super) use artist_feedback::{
    get_artist_feedback, remove_artist_feedback, set_artist_feedback,
};
pub(crate) use clusters::{collection_models, current_models};
pub(super) use feedback::{
    get_discovery_feedback, get_less_like_this, record_discovery_feedback, record_less_like_this,
    undo_discovery_feedback, undo_less_like_this,
};
use inputs::read_inputs;
pub(crate) use jobs::poll as poll_taste_refresh;
pub use jobs::run_taste_refresh;

const DAY_MS: i64 = 86_400_000;
const SHORT_DAYS: i64 = 90;
const LONG_DAYS: i64 = 365;
pub(crate) const CONFIG_VERSION: &str = "listening-v3";

#[derive(Serialize)]
struct Profile {
    version: i64,
    source_watermark: i64,
    config_version: &'static str,
    calculated_at: String,
    short: Horizon,
    long: Horizon,
}

#[derive(Deserialize, Serialize)]
struct Horizons {
    short: Horizon,
    long: Horizon,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    models: Vec<clusters::ClusterModel>,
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
    #[serde(skip)]
    mass: f64,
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
        let horizons: Horizons =
            serde_json::from_str(&self.profile).map_err(|_| AuthFailure::Unavailable)?;
        Ok(Profile {
            version: self.version,
            source_watermark: self.source_watermark,
            config_version: CONFIG_VERSION,
            calculated_at: iso_time(self.updated_at)?,
            short: horizons.short,
            long: horizons.long,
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
    let mut read = database.begin().await?;
    let account = require_active(&mut *read, headers).await?;
    let user = &account.user_id;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let sources = read_sources(&mut read, user).await?;
    if let Some(snapshot) = fresh_snapshot(&mut read, user, now, &sources).await? {
        read.commit().await?;
        return Ok(snapshot);
    }
    let mut profile = read_inputs(&mut read, user, now).await?.build(now);
    clusters::refresh(&mut read, user, &mut profile).await?;
    let expires = valid_until(&mut read, user, now).await?;
    read.commit().await?;

    let mut write = database.begin_with("BEGIN IMMEDIATE").await?;
    let writer = require_active(&mut *write, headers).await?;
    let verified_at = now_ms().ok_or(AuthFailure::Unavailable)?;
    let current = read_sources(&mut write, user).await?;
    if writer.user_id != *user {
        return Err(AuthFailure::Unavailable);
    }
    if let Some(snapshot) = fresh_snapshot(&mut write, user, verified_at, &current).await? {
        write.commit().await?;
        return Ok(snapshot);
    }
    if sources != current || !(now..expires).contains(&verified_at) {
        return Err(AuthFailure::Unavailable);
    }
    let snapshot = save_snapshot(&mut write, user, &sources, now, expires, profile).await?;
    write.commit().await?;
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
