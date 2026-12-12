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
