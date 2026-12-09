//! Candidate pool: owner-specific profile, availability and bounded catalog reads.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

use super::{
    date_string, embedding_scoring, Candidate, Pool, ScoringSource, DAY_MS, TASTE_CONFIG_VERSION,
};

const SOURCE_LIMIT: usize = 200;
const TOTAL_LIMIT: usize = 1_000;
const ARTIST_POOL_LIMIT: i64 = 10;
const TOP_ARTISTS: usize = 20;
const CHUNK: usize = 400;

#[derive(Debug, Deserialize)]
struct Weight {
    id: String,
    weight: f64,
    #[serde(default)]
    negative: f64,
}

#[derive(Debug, Default, Deserialize)]
struct HorizonSlice {
    #[serde(default)]
    recordings: Vec<Weight>,
    #[serde(default)]
    artists: Vec<Weight>,
}

#[derive(Debug, Default, Deserialize)]
struct ProfileJson {
    #[serde(default)]
    short: HorizonSlice,
    #[serde(default)]
    long: HorizonSlice,
}

// Строка загрузки записи: id, work_id, список исполнителей, релиз, дата.
type RecordingRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

pub(crate) async fn build_pool(
    database: &mut SqliteConnection,
    user: &str,
    device: Option<&str>,
    now: i64,
) -> Result<Pool, AuthFailure> {
    let raw_profile: Option<(i64, String)> = sqlx::query_as(
        "SELECT version, profile FROM taste_profiles WHERE user_id = ? AND config_version = ?",
    )
    .bind(user)
    .bind(TASTE_CONFIG_VERSION)
    .fetch_optional(&mut *database)
    .await?;
    let (profile, profile_version) = match raw_profile {
        Some((version, profile)) => (
            serde_json::from_str(&profile).map_err(|_| AuthFailure::Unavailable)?,
            Some(version),
        ),
        None => (ProfileJson::default(), None),
    };
    let followed: HashSet<String> = sqlx::query_scalar(
        "SELECT entity_id FROM followed_artists WHERE user_id = ? AND active = 1",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?
    .into_iter()
    .collect();
    let liked: Vec<String> = sqlx::query_scalar(
        "SELECT entity_id FROM likes WHERE user_id = ? AND active = 1 ORDER BY changed_at DESC, entity_id LIMIT 200",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?;
    let qualified: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM playback_attempts
         WHERE user_id = ? AND terminal IS NOT 'skip' AND qualified = 1
         GROUP BY recording_id ORDER BY max(started_at) DESC, recording_id LIMIT 200",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?;
    let saved: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT t.recording_id FROM saved_albums s
         JOIN releases rel ON rel.group_id = s.entity_id
         JOIN release_tracks t ON t.release_id = rel.id
         WHERE s.user_id = ? AND s.active = 1 ORDER BY t.recording_id LIMIT 200",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?;
    let last_attempt: HashMap<String, i64> = sqlx::query_as(
        "SELECT recording_id, max(started_at) FROM playback_attempts WHERE user_id = ? GROUP BY recording_id",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?
    .into_iter()
    .collect();
    let familiar = balanced_sources([liked, qualified, saved], SOURCE_LIMIT);

    let available: HashSet<String> = match device {
        Some(device) => {
            sqlx::query_scalar(
                "SELECT recording_id FROM device_availability
             WHERE user_id = ? AND device_id = ? AND state = 'available'",
            )
            .bind(user)
            .bind(device)
            .fetch_all(&mut *database)
            .await?
        }
        None => {
            sqlx::query_scalar(
                "SELECT DISTINCT a.recording_id FROM device_availability a
             JOIN devices d ON d.user_id = a.user_id AND d.id = a.device_id
             WHERE a.user_id = ? AND a.state = 'available' AND d.revoked_at IS NULL",
            )
            .bind(user)
            .fetch_all(&mut *database)
            .await?
        }
    }
    .into_iter()
    .collect();

    // Профиль вкуса задаёт интерес A и негативы D по исполнителям и записям.
    let mut affinity: HashMap<String, f64> = HashMap::new();
    let mut negative: HashMap<String, f64> = HashMap::new();
    for entry in &profile.long.artists {
        affinity.insert(entry.id.clone(), entry.weight);
        negative.insert(entry.id.clone(), entry.negative);
    }
    for entry in &profile.short.artists {
        let slot = affinity.entry(entry.id.clone()).or_insert(0.0);
        *slot = slot.max(entry.weight);
    }
    for entry in &profile.long.recordings {
        negative.insert(entry.id.clone(), entry.negative);
    }

    // Источники кандидатов: знакомые записи, каталог топ-исполнителей профиля
    // (по профилю и отслеживаемым), свежие релизы. До 200 на источник, до 1000 всего.
    let mut ids: Vec<String> = familiar.iter().cloned().collect();
    ids.sort();
    let mut interest: Vec<(&String, &f64)> = affinity.iter().collect();
    interest.sort_by(|(id_a, left), (id_b, right)| {
        right
            .partial_cmp(left)
            .unwrap_or(Ordering::Equal)
            .then_with(|| id_a.cmp(id_b))
    });
    let mut seeds: HashSet<String> = interest
        .iter()
        .take(TOP_ARTISTS)
        .map(|(artist, _)| (*artist).clone())
        .collect();
    seeds.extend(followed.iter().cloned());
    let mut seeds: Vec<String> = seeds.into_iter().collect();
    seeds.sort();
    for artist in &seeds {
        let pool: Vec<String> = sqlx::query_scalar(
            "SELECT c.recording_id FROM recording_credits c
             JOIN recordings r ON r.id = c.recording_id
             WHERE c.role = 'credited' AND c.artist_id = ? AND r.merged_to IS NULL
             ORDER BY r.added_at DESC, r.id LIMIT ?",
        )
        .bind(artist)
        .bind(ARTIST_POOL_LIMIT)
        .fetch_all(&mut *database)
        .await?;
        ids.extend(pool);
    }
    let recent: Vec<String> = sqlx::query_scalar(
        "SELECT t.recording_id FROM release_tracks t
         JOIN releases rel ON rel.id = t.release_id
         JOIN release_groups g ON g.id = rel.group_id
         JOIN recordings r ON r.id = t.recording_id
         WHERE g.date_precision = 'day' AND g.first_date >= ? AND r.merged_to IS NULL
         GROUP BY t.recording_id
         ORDER BY max(g.first_date) DESC, t.recording_id LIMIT ?",
    )
    .bind(date_string(now - 90 * DAY_MS))
    .bind(i64::try_from(SOURCE_LIMIT).unwrap_or(i64::MAX))
    .fetch_all(&mut *database)
    .await?;
    ids.extend(recent);
    let unique: Vec<String> = {
        let mut seen = HashSet::new();
        ids.into_iter()
            .filter(|id| seen.insert(id.clone()))
            .take(TOTAL_LIMIT)
            .collect()
    };

    let mut candidates = Vec::new();
    for chunk in unique.chunks(CHUNK) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let mut query = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT r.id, r.work_id,
                    (SELECT group_concat(c.artist_id) FROM recording_credits c
                      WHERE c.recording_id = r.id AND c.role = 'credited'
                      ORDER BY c.position) AS artists,
                    (SELECT t.release_id FROM release_tracks t
                      WHERE t.recording_id = r.id ORDER BY t.release_id LIMIT 1) AS release_id,
                    (SELECT g.first_date FROM release_tracks t2
                      JOIN releases rel2 ON rel2.id = t2.release_id
                      JOIN release_groups g ON g.id = rel2.group_id
                      WHERE t2.recording_id = r.id AND g.date_precision = 'day'
                      ORDER BY g.first_date DESC LIMIT 1) AS first_date
             FROM recordings r
             WHERE r.merged_to IS NULL AND r.id IN ({placeholders})"
        )));
        for id in chunk {
            query = query.bind(id);
        }
        let rows: Vec<RecordingRow> = query.fetch_all(&mut *database).await?;

        for (id, work_id, artists, release_id, first_date) in rows {
            if !available.contains(&id) {
                continue;
            }
            let artists: Vec<String> = artists
                .map(|list| list.split(',').map(str::to_owned).collect())
                .unwrap_or_default();
            candidates.push(Candidate {
                familiar: familiar.contains(&id),
                work_id: work_id.unwrap_or_else(|| id.clone()),
                lead_artist: artists.first().cloned(),
                artists,
                id,
                release_id,
                first_date,
                embedding_cosine: None,
                embedding_version: None,
                scoring_source: ScoringSource::Tags,
                embedding_vector: None,
            });
        }
    }

    // Only positive, owner-specific reference recordings. The bounded metadata
    // pool is selected before any candidate BLOB is fetched.
    let mut references: Vec<String> = familiar
        .iter()
        .filter(|id| negative.get(*id).copied().unwrap_or(0.0) <= 0.0)
        .cloned()
        .collect();
    references.sort();
    embedding_scoring::apply(database, &mut candidates, &references).await?;

    Ok(Pool {
        candidates,
        profile_version,
        followed,
        affinity,
        negative,
        last_attempt,
    })
}

fn balanced_sources(sources: [Vec<String>; 3], limit: usize) -> HashSet<String> {
    let mut sources = sources.map(Vec::into_iter);
    let mut result = HashSet::new();
    while result.len() < limit {
        let mut progressed = false;
        for source in &mut sources {
            for id in source.by_ref() {
                if result.insert(id) {
                    progressed = true;
                    break;
                }
            }
            if result.len() == limit {
                return result;
            }
        }
        if !progressed {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balances_sources_without_spending_budget_on_duplicates() {
        let liked = (0..200).map(|id| format!("liked-{id}")).collect();
        let qualified = vec!["liked-0".into(), "played".into()];
        let saved = vec!["liked-0".into(), "album".into()];
        let result = balanced_sources([liked, qualified, saved], 5);
        assert_eq!(result.len(), 5);
        assert!(result.contains("played"));
        assert!(result.contains("album"));
        assert!(result.contains("liked-2"));
    }
}
