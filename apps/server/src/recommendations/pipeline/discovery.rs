use std::collections::{HashMap, HashSet};

use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

pub(super) async fn sample(
    database: &mut SqliteConnection,
    limit: i64,
    scan_limit: i64,
) -> Result<Vec<String>, AuthFailure> {
    Ok(sqlx::query_scalar(
        "WITH recent AS (
            SELECT id, added_at FROM recordings
            WHERE merged_to IS NULL ORDER BY added_at DESC, id DESC LIMIT ?
         ), credited AS (
            SELECT r.id, r.added_at,
                (SELECT artist_id FROM recommendation_credits c
                 WHERE c.recording_id = r.id AND c.role = 'credited'
                 ORDER BY c.position LIMIT 1) AS artist
            FROM recent r
         )
         SELECT id FROM credited ORDER BY
            row_number() OVER (PARTITION BY artist ORDER BY added_at DESC, id),
            added_at DESC, id LIMIT ?",
    )
    .bind(scan_limit)
    .bind(limit)
    .fetch_all(database)
    .await?)
}

// Likes and listening are useful seeds before the taste profile is materialized.
pub(super) async fn add_familiar_artists(
    database: &mut SqliteConnection,
    familiar: &HashSet<String>,
    affinity: &mut HashMap<String, f64>,
) -> Result<(), AuthFailure> {
    let ids = serde_json::to_string(familiar).map_err(|_| AuthFailure::Unavailable)?;
    let artists: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT c.artist_id FROM json_each(?) j
         JOIN recommendation_credits c ON c.recording_id = j.value
         WHERE c.role = 'credited'",
    )
    .bind(ids)
    .fetch_all(database)
    .await?;
    for artist in artists {
        affinity.entry(artist).or_insert(0.25);
    }
    Ok(())
}

// Different catalog IDs may describe the same provider track. This affects
// recommendation selection only: never merge recordings or audio sources.
pub(super) async fn deduplicate(
    db: &mut SqliteConnection,
    candidates: &mut Vec<super::Candidate>,
    radio: Option<&super::radio::Neighborhood>,
) -> Result<(), AuthFailure> {
    let ids = candidates
        .iter()
        .map(|candidate| candidate.id.as_str())
        .collect::<Vec<_>>();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT e.entity_id, json_extract(e.value, '$.discovery_id')
         FROM json_each(?) j JOIN metadata_evidence e ON e.entity_id = j.value
         WHERE e.kind = 'recording' AND e.field = 'metadata' AND e.origin = 'deezer'
           AND json_type(e.value, '$.discovery_id') = 'text'
         ORDER BY e.observed_at, e.id",
    )
    .bind(serde_json::to_string(&ids).map_err(|_| AuthFailure::Unavailable)?)
    .fetch_all(db)
    .await?;
    let identities: HashMap<_, _> = rows.into_iter().collect();
    let priority = |candidate: &super::Candidate| {
        (
            radio.is_some_and(|station| candidate.id == station.seed_id),
            candidate.downloaded,
            candidate.liked,
            candidate.familiar,
        )
    };
    let mut best: HashMap<&str, &super::Candidate> = HashMap::new();
    for candidate in candidates.iter() {
        let Some(identity) = identities.get(&candidate.id) else {
            continue;
        };
        let entry = best.entry(identity).or_insert(candidate);
        if priority(candidate) > priority(entry)
            || (priority(candidate) == priority(entry) && candidate.id < entry.id)
        {
            *entry = candidate;
        }
    }
    let keep: HashSet<_> = best
        .values()
        .map(|candidate| candidate.id.clone())
        .collect();
    candidates.retain(|candidate| {
        !identities.contains_key(&candidate.id) || keep.contains(&candidate.id)
    });
    Ok(())
}

pub(super) async fn track_neighbors(
    db: &mut SqliteConnection,
    familiar: &HashSet<String>,
) -> Result<Vec<String>, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT e.candidate_id FROM json_each(?) j
         JOIN recommendation_track_relations e ON e.seed_id = j.value
         JOIN recordings r ON r.id = e.candidate_id AND r.merged_to IS NULL
         GROUP BY e.candidate_id ORDER BY min(e.position), e.candidate_id LIMIT 200",
    )
    .bind(serde_json::to_string(familiar).map_err(|_| AuthFailure::Unavailable)?)
    .fetch_all(db)
    .await?)
}
