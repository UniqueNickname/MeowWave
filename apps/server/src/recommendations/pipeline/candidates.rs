//! Candidate pool: owner-specific profile, availability and bounded catalog reads.
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;
use crate::recommendations::models::SeedKind;

use super::{
    date_string, embedding_scoring, tags, Candidate, Pool, ScoringSource, Template, DAY_MS,
    TASTE_CONFIG_VERSION,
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
    Option<String>,
    bool,
    bool,
    bool,
    bool,
    bool,
);

pub(crate) async fn build_pool(
    database: &mut SqliteConnection,
    user: &str,
    device: Option<&str>,
    now: i64,
) -> Result<Pool, AuthFailure> {
    build(database, user, device, now, None, &[]).await
}

pub(crate) async fn build_thematic_pool(
    database: &mut SqliteConnection,
    user: &str,
    now: i64,
    templates: &[Template],
) -> Result<Pool, AuthFailure> {
    build(database, user, None, now, None, templates).await
}

pub(crate) async fn build_radio_pool(
    database: &mut SqliteConnection,
    user: &str,
    device: Option<&str>,
    now: i64,
    kind: SeedKind,
    seed_id: &str,
) -> Result<Pool, AuthFailure> {
    let neighborhood = super::radio::Neighborhood::load(database, kind, seed_id).await?;
    build(database, user, device, now, Some(neighborhood), &[]).await
}

async fn build(
    database: &mut SqliteConnection,
    user: &str,
    device: Option<&str>,
    now: i64,
    radio: Option<super::radio::Neighborhood>,
    templates: &[Template],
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
    let familiar = balanced_sources([liked, qualified, saved], SOURCE_LIMIT * 3);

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
    let mut recording_affinity = HashMap::new();
    for (horizon, factor) in [(&profile.short, 0.65), (&profile.long, 0.35)] {
        for entry in &horizon.artists {
            *affinity.entry(entry.id.clone()).or_default() += factor * entry.weight;
            *negative.entry(entry.id.clone()).or_default() += factor * entry.negative;
        }
        for entry in &horizon.recordings {
            *recording_affinity.entry(entry.id.clone()).or_default() += factor * entry.weight;
            *negative.entry(entry.id.clone()).or_default() += factor * entry.negative;
        }
    }
    let less_like_this: Vec<String> =
        sqlx::query_scalar("SELECT recording_id FROM taste_recording_feedback WHERE user_id = ?")
            .bind(user)
            .fetch_all(&mut *database)
            .await?;
    for recording in less_like_this {
        negative.insert(recording, 1.0);
    }
    if radio.is_some() {
        let skips: Vec<(String, i64)> = sqlx::query_as(
            "SELECT recording_id, count(*) FROM playback_attempts
             WHERE user_id = ? AND started_at BETWEEN ? AND ? AND quick_skip = 1 GROUP BY recording_id",
        )
        .bind(user).bind(now - 3 * DAY_MS).bind(now)
        .fetch_all(&mut *database).await?;
        for (recording, count) in skips {
            let recent = -(-0.2 * count as f64).exp_m1();
            let penalty = negative.entry(recording).or_default();
            *penalty = penalty.max(recent);
        }
    }
    super::discovery::add_familiar_artists(database, &familiar, &mut affinity).await?;
    let max_affinity = affinity.values().copied().fold(0.0, f64::max);
    if max_affinity > 0.0 {
        affinity
            .values_mut()
            .for_each(|weight| *weight /= max_affinity);
    }

    let mut ids = match &radio {
        Some(neighborhood) => neighborhood.recordings(database).await?,
        None => catalog_ids(database, &familiar, &affinity, &followed, now).await?,
    };
    if !templates.is_empty() {
        let mut targeted = super::thematic_candidates::ids(database, templates).await?;
        targeted.append(&mut ids);
        let mut seen = HashSet::new();
        targeted.retain(|id| seen.insert(id.clone()));
        targeted.truncate(TOTAL_LIMIT);
        ids = targeted;
    }
    let mut references: Vec<(String, f64)> = match &radio {
        Some(station) if matches!(station.kind, SeedKind::Recording) => {
            vec![(station.seed_id.clone(), 1.0)]
        }
        Some(station) => super::radio::artist_tracks(database, &station.artists, 3)
            .await?
            .into_iter()
            .map(|id| (id, 1.0))
            .collect(),
        None => familiar
            .iter()
            .filter_map(|id| {
                let weight = recording_affinity.get(id).copied().unwrap_or(0.25)
                    * (1.0 - negative.get(id).copied().unwrap_or_default());
                (weight > 0.0).then(|| (id.clone(), weight))
            })
            .collect(),
    };
    references.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(a.cmp(b)));
    let embedding_profiles = embedding_scoring::profiles(database, &references).await?;
    if let Some(profile) = embedding_profiles.first() {
        let excluded = ids.iter().map(String::as_str).collect::<HashSet<_>>();
        let neighbors = embedding_scoring::nearest(database, profile, &excluded).await?;
        // Keep room for acoustic matches even when the metadata sources filled their budgets.
        ids.truncate(TOTAL_LIMIT - neighbors.len());
        ids.extend(neighbors);
    }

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
                    (SELECT group_concat(c.artist_id ORDER BY c.position) FROM recommendation_credits c
                      WHERE c.recording_id = r.id AND c.role = 'credited') AS artists,
                    (SELECT t.release_id FROM release_tracks t
                      WHERE t.recording_id = r.id ORDER BY t.release_id LIMIT 1) AS release_id,
                    (SELECT rel.group_id FROM release_tracks t JOIN releases rel ON rel.id = t.release_id
                      WHERE t.recording_id = r.id ORDER BY t.release_id LIMIT 1) AS release_group_id,
                    (SELECT g.first_date FROM release_tracks t2
                      JOIN releases rel2 ON rel2.id = t2.release_id
                      JOIN release_groups g ON g.id = rel2.group_id
                      WHERE t2.recording_id = r.id AND g.date_precision = 'day'
                      ORDER BY g.first_date LIMIT 1) AS first_date,
                    EXISTS(SELECT 1 FROM recording_sources s WHERE s.recording_id = r.id),
                    EXISTS(SELECT 1 FROM audio_assets a
                      JOIN storage_audio_objects ao ON ao.asset_id = a.id
                      JOIN storage_objects o ON o.node_id = ao.node_id AND o.object_key = ao.object_key
                      WHERE a.recording_id = r.id AND a.verification_state = 'verified' AND o.status = 'ready'),
                    EXISTS(SELECT 1 FROM likes l WHERE l.user_id = ? AND l.entity_id = r.id AND l.active = 1),
                    EXISTS(SELECT 1 FROM playback_attempts p
                        WHERE p.user_id = ? AND p.recording_id = r.id AND p.qualified = 1 AND p.terminal IS NOT 'skip'),
                    (coalesce(r.duration_ms, 0) BETWEEN 1 AND 1205000 AND r.version_kind IN ('master', 'unknown'))
             FROM recordings r
             WHERE r.merged_to IS NULL AND r.id IN ({placeholders})"
        )));
        query = query.bind(user).bind(user);
        for id in chunk {
            query = query.bind(id);
        }
        let rows: Vec<RecordingRow> = query.fetch_all(&mut *database).await?;

        for (
            id,
            work_id,
            artists,
            release_id,
            release_group_id,
            first_date,
            known_source,
            shared_copy,
            liked,
            listened,
            searchable,
        ) in rows
        {
            let artists: Vec<String> = artists
                .map(|list| list.split(',').map(str::to_owned).collect())
                .unwrap_or_default();
            // Credited metadata supports a lazy lookup by title and artist at playback.
            if !available.contains(&id)
                && !known_source
                && !shared_copy
                && (!searchable || artists.is_empty())
            {
                continue;
            }
            candidates.push(Candidate {
                familiar: familiar.contains(&id) || liked || listened,
                liked,
                downloaded: available.contains(&id),
                work_id: work_id.unwrap_or_else(|| id.clone()),
                lead_artist: artists.first().cloned(),
                artists,
                id,
                release_id,
                release_group_id,
                first_date,
                source_quality: if shared_copy {
                    1.0
                } else if known_source {
                    0.9
                } else {
                    0.5
                },
                tags: HashMap::new(),
                recording_tags: HashSet::new(),
                embedding_cosine: None,
                embedding_version: None,
                scoring_source: ScoringSource::Metadata,
                embedding_vector: None,
            });
        }
    }

    super::discovery::deduplicate(database, &mut candidates, radio.as_ref()).await?;
    embedding_scoring::apply(database, &mut candidates, &embedding_profiles).await?;
    tags::apply(database, &mut candidates).await?;
    let (tags, negative_tags) = tags::profile(&candidates, &recording_affinity, &negative);
    let reference_tags = radio.as_ref().map_or(&tags, |station| &station.tags);
    for candidate in &mut candidates {
        if candidate.scoring_source == ScoringSource::Metadata
            && !reference_tags.is_empty()
            && !candidate.tags.is_empty()
        {
            candidate.scoring_source = ScoringSource::Tags;
        }
    }

    Ok(Pool {
        candidates,
        profile_version,
        followed,
        affinity,
        negative,
        last_attempt,
        tags,
        negative_tags,
        radio,
    })
}

async fn catalog_ids(
    database: &mut SqliteConnection,
    familiar: &HashSet<String>,
    affinity: &HashMap<String, f64>,
    followed: &HashSet<String>,
    now: i64,
) -> Result<Vec<String>, AuthFailure> {
    // Источники кандидатов: знакомые записи, каталог топ-исполнителей профиля
    // (по профилю и отслеживаемым), свежие релизы. До 200 на источник, до 1000 всего.
    let mut ids: Vec<String> = familiar.iter().cloned().collect();
    ids.sort();
    ids.extend(super::discovery::track_neighbors(database, familiar).await?);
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
    seeds.sort_by(|left, right| {
        affinity
            .get(right)
            .copied()
            .unwrap_or_default()
            .total_cmp(&affinity.get(left).copied().unwrap_or_default())
            .then_with(|| left.cmp(right))
    });
    for artist in seeds.iter().take(TOP_ARTISTS) {
        let pool: Vec<String> = sqlx::query_scalar(
            "SELECT c.recording_id FROM recommendation_credits c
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
         WHERE g.date_precision = 'day' AND g.first_date BETWEEN ? AND ? AND r.merged_to IS NULL
         GROUP BY t.recording_id
         ORDER BY max(g.first_date) DESC, t.recording_id LIMIT ?",
    )
    .bind(date_string(now - 90 * DAY_MS))
    .bind(date_string(now))
    .bind(i64::try_from(SOURCE_LIMIT).unwrap_or(i64::MAX))
    .fetch_all(&mut *database)
    .await?;
    ids.extend(recent);
    seeds.truncate(TOP_ARTISTS);
    ids.extend(tags::neighbors(database, &seeds, SOURCE_LIMIT as i64).await?);
    let related: Vec<String> = sqlx::query_scalar(
        "WITH artists AS (
            SELECT DISTINCT e.related_artist_id FROM json_each(?) j
            JOIN recommendation_artist_relations e ON e.artist_id = j.value
            ORDER BY e.related_artist_id LIMIT 40
         ), tracks AS (
            SELECT c.recording_id, row_number() OVER (
                PARTITION BY c.artist_id ORDER BY r.added_at DESC, r.id
            ) AS position
            FROM artists a JOIN recommendation_credits c ON c.artist_id = a.related_artist_id
            JOIN recordings r ON r.id = c.recording_id AND r.merged_to IS NULL
            WHERE c.role = 'credited'
         )
         SELECT recording_id FROM tracks GROUP BY recording_id
         ORDER BY min(position), recording_id LIMIT ?",
    )
    .bind(serde_json::to_string(&seeds).map_err(|_| AuthFailure::Unavailable)?)
    .bind(SOURCE_LIMIT as i64)
    .fetch_all(&mut *database)
    .await?;
    ids.extend(related);
    let starter =
        super::discovery::sample(database, SOURCE_LIMIT as i64, TOTAL_LIMIT as i64).await?;
    // Reserve room for catalog discovery even for users with many favorite artists.
    let mut seen: HashSet<_> = starter.iter().cloned().collect();
    ids.retain(|id| seen.insert(id.clone()));
    ids.truncate(TOTAL_LIMIT - starter.len());
    ids.extend(starter);
    Ok(ids)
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
