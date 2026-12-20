use super::*;

pub(super) struct Inputs {
    likes: Vec<String>,
    saved: Vec<(String, f64)>,
    followed: Vec<String>,
    feedback: Vec<String>,
    artists_by_recording: BTreeMap<String, Vec<String>>,
    short: Vec<DailySignal>,
    long: Vec<DailySignal>,
}

pub(super) async fn read_inputs(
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
    let saved: Vec<(String, f64)> = sqlx::query_as(
        "WITH album_tracks AS (
            SELECT DISTINCT s.entity_id, r.id AS recording_id
            FROM saved_albums s JOIN releases rel ON rel.group_id = s.entity_id
            JOIN release_tracks t ON t.release_id = rel.id
            JOIN recordings r ON r.id = t.recording_id AND r.merged_to IS NULL
            WHERE s.user_id = ? AND s.active = 1
         ), weights AS (
            SELECT recording_id, 1.0 / count(*) OVER (PARTITION BY entity_id) AS weight
            FROM album_tracks
         )
         SELECT recording_id, sum(weight) FROM weights GROUP BY recording_id ORDER BY recording_id",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?;
    let followed = sqlx::query_scalar(
        "SELECT entity_id FROM canonical_followed_artists WHERE user_id = ? AND active = 1 ORDER BY entity_id",
    )
    .bind(user).fetch_all(&mut *database).await?;
    let feedback = sqlx::query_scalar(
        "SELECT recording_id FROM taste_recording_feedback WHERE user_id = ? ORDER BY recording_id",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?;
    let credits: Vec<(String, String)> = sqlx::query_as(
        "WITH own_recordings AS (
             SELECT recording_id FROM playback_attempts WHERE user_id = ?1 AND started_at >= ?2 AND started_at < ?3
             UNION
             SELECT entity_id FROM likes WHERE user_id = ?1 AND active = 1
             UNION
             SELECT recording_id FROM taste_recording_feedback WHERE user_id = ?1
             UNION
             SELECT t.recording_id FROM saved_albums s
             JOIN releases rel ON rel.group_id = s.entity_id
             JOIN release_tracks t ON t.release_id = rel.id
             WHERE s.user_id = ?1 AND s.active = 1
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
        saved,
        followed,
        feedback,
        artists_by_recording,
        short,
        long,
    })
}

impl Inputs {
    pub(super) fn build(self, now: i64) -> Horizons {
        let day = now.div_euclid(DAY_MS);
        let short = self.build_horizon(&self.short, day, 14.0);
        let long = self.build_horizon(&self.long, day, 90.0);
        Horizons {
            short,
            long,
            models: Vec::new(),
        }
    }

    fn build_horizon(&self, days: &[DailySignal], today: i64, half_life_days: f64) -> Horizon {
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
                let mass = recordings.entry(signal.recording_id.clone()).or_default();
                mass.positive += positive * decay;
                mass.negative += negative * decay;
            }
        }
        for recording in &self.likes {
            recordings.entry(recording.clone()).or_default().positive += 2.0;
        }
        for (recording, weight) in &self.saved {
            recordings.entry(recording.clone()).or_default().positive += weight;
        }
        for recording in &self.feedback {
            recordings.entry(recording.clone()).or_default().negative += 6.0;
        }

        let mut artists: BTreeMap<String, Mass> = BTreeMap::new();
        for (recording, mass) in &recordings {
            if let Some(credits) = self.artists_by_recording.get(recording) {
                let count = credits.len() as f64;
                for artist in credits {
                    let artist = artists.entry(artist.clone()).or_default();
                    artist.positive += mass.positive / count;
                    artist.negative += mass.negative / count;
                }
            }
        }
        for artist in &self.followed {
            artists.entry(artist.clone()).or_default().positive += 2.0;
        }
        Horizon {
            recordings: normalize(recordings),
            artists: normalize(artists),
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
            mass: mass.positive,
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
