//! Bounded thematic discovery from catalog evidence, independent of daily sampling.
use std::collections::{HashMap, HashSet};

use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

use super::{Predicate, Template};

const PER_TEMPLATE: i64 = 100;
const TARGETED_LIMIT: usize = 600;

pub(super) async fn ids(
    db: &mut SqliteConnection,
    templates: &[Template],
) -> Result<Vec<String>, AuthFailure> {
    let raw: Vec<String> =
        sqlx::query_scalar("SELECT tag FROM recording_tags UNION SELECT tag FROM artist_tags")
            .fetch_all(&mut *db)
            .await?;
    let mut vocabulary: HashMap<String, Vec<String>> = HashMap::new();
    for tag in raw {
        vocabulary
            .entry(crate::catalog::search_key(&tag))
            .or_default()
            .push(tag);
    }
    let mut sources = Vec::new();
    for template in templates {
        sources.push(
            matching_ids(db, &template.predicate, &vocabulary)
                .await?
                .into_iter(),
        );
    }
    Ok(balanced(&mut sources))
}

fn balanced(sources: &mut [std::vec::IntoIter<String>]) -> Vec<String> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    while result.len() < TARGETED_LIMIT {
        let mut progressed = false;
        for source in sources.iter_mut() {
            if let Some(id) = source.find(|id| seen.insert(id.clone())) {
                result.push(id);
                progressed = true;
                if result.len() == TARGETED_LIMIT {
                    return result;
                }
            }
        }
        if !progressed {
            break;
        }
    }
    result
}

fn raw_tags(tags: &[String], vocabulary: &HashMap<String, Vec<String>>) -> Vec<String> {
    tags.iter()
        .filter_map(|tag| vocabulary.get(tag))
        .flatten()
        .cloned()
        .collect()
}

async fn matching_ids(
    db: &mut SqliteConnection,
    predicate: &Predicate,
    vocabulary: &HashMap<String, Vec<String>>,
) -> Result<Vec<String>, AuthFailure> {
    let tags = raw_tags(&predicate.tags_any, vocabulary);
    let recording_tags = raw_tags(&predicate.recording_tags_any, vocabulary);
    if (!predicate.tags_any.is_empty() && tags.is_empty())
        || (!predicate.recording_tags_any.is_empty() && recording_tags.is_empty())
    {
        return Ok(Vec::new());
    }
    let from = match (predicate.decade, predicate.min_year) {
        (Some(decade), Some(min)) => Some(decade.max(min)),
        (decade, min) => decade.or(min),
    };
    let to = match (predicate.decade, predicate.max_year) {
        (Some(decade), Some(max)) => Some((decade + 9).min(max)),
        (decade, max) => decade.map(|year| year + 9).or(max),
    };
    if tags.is_empty() && recording_tags.is_empty() && from.is_none() && to.is_none() {
        return Ok(Vec::new());
    }
    let tags = serde_json::to_string(&tags).map_err(|_| AuthFailure::Unavailable)?;
    let recording_tags =
        serde_json::to_string(&recording_tags).map_err(|_| AuthFailure::Unavailable)?;
    // Match raw catalog tags through the indexed tag columns; normalize the
    // vocabulary once above using the same routine as the final predicate.
    // The final candidate predicate remains authoritative for all evidence.
    Ok(sqlx::query_scalar(
        "WITH tagged AS (
            SELECT t.recording_id FROM json_each(?1) j JOIN recording_tags t ON t.tag = j.value
            UNION
            SELECT c.recording_id FROM json_each(?1) j JOIN artist_tags t ON t.tag = j.value
                JOIN recommendation_credits c ON c.artist_id = t.artist_id AND c.role = 'credited'
         ), recording_tagged AS (
            SELECT t.recording_id FROM json_each(?2) j JOIN recording_tags t ON t.tag = j.value
         ), eligible AS (
         SELECT r.id, r.added_at, coalesce((
             SELECT c.artist_id FROM recommendation_credits c
             WHERE c.recording_id=r.id AND c.role='credited'
             ORDER BY c.position,c.artist_id LIMIT 1
         ), r.id) AS lead_artist FROM recordings r
         WHERE r.merged_to IS NULL
           AND (?1 = '[]' OR r.id IN (SELECT recording_id FROM tagged))
           AND (?2 = '[]' OR r.id IN (SELECT recording_id FROM recording_tagged))
           AND ((?3 IS NULL AND ?4 IS NULL) OR EXISTS (
             SELECT 1 FROM release_tracks t JOIN releases rel ON rel.id = t.release_id
             JOIN release_groups g ON g.id = rel.group_id
             WHERE t.recording_id = r.id AND g.date_precision IN ('day','month','year')
               AND g.first_date IS NOT NULL
             GROUP BY t.recording_id
             HAVING (?3 IS NULL OR CAST(substr(min(g.first_date),1,4) AS INTEGER) >= ?3)
                AND (?4 IS NULL OR CAST(substr(min(g.first_date),1,4) AS INTEGER) <= ?4)
           ))
         )
         SELECT id FROM eligible
         ORDER BY row_number() OVER (PARTITION BY lead_artist ORDER BY added_at DESC,id),
                  added_at DESC,id LIMIT ?5",
    )
    .bind(tags)
    .bind(recording_tags)
    .bind(from)
    .bind(to)
    .bind(PER_TEMPLATE)
    .fetch_all(db)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balances_templates_and_deduplicates_before_spending_the_budget() {
        let mut sources = [
            vec!["a".into(), "b".into(), "c".into()].into_iter(),
            vec!["a".into(), "d".into(), "e".into()].into_iter(),
        ];
        assert_eq!(balanced(&mut sources), ["a", "d", "b", "e", "c"]);
    }
}
