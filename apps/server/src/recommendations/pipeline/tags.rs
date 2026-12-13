use std::collections::{HashMap, HashSet};

use sqlx::{QueryBuilder, Sqlite, SqliteConnection};

use crate::auth::AuthFailure;

use super::Candidate;

pub(super) type Tags = HashMap<String, f64>;

pub(super) async fn apply(
    db: &mut SqliteConnection,
    candidates: &mut [Candidate],
) -> Result<(), AuthFailure> {
    for chunk in candidates.chunks_mut(400) {
        let mut query =
            QueryBuilder::<Sqlite>::new("WITH selected(id) AS (SELECT value FROM json_each(");
        let ids = chunk
            .iter()
            .map(|candidate| candidate.id.as_str())
            .collect::<Vec<_>>();
        query.push_bind(serde_json::to_string(&ids).map_err(|_| AuthFailure::Unavailable)?);
        query.push("))
            SELECT s.id, t.tag, t.weight, 1 FROM selected s JOIN recording_tags t ON t.recording_id = s.id
            UNION ALL
            SELECT s.id, t.tag, t.weight, 0 FROM selected s
            JOIN recommendation_credits c ON c.recording_id = s.id AND c.role = 'credited'
            JOIN artist_tags t ON t.artist_id = c.artist_id
            ORDER BY 1, 2");
        let mut rows: HashMap<String, Tags> = HashMap::new();
        let mut recording_tags: HashMap<String, HashSet<String>> = HashMap::new();
        for (id, tag, weight, recording) in query
            .build_query_as::<(String, String, f64, bool)>()
            .fetch_all(&mut *db)
            .await?
        {
            let key = crate::catalog::search_key(&tag);
            if !key.is_empty() && weight.is_finite() && weight > 0.0 {
                if recording {
                    recording_tags
                        .entry(id.clone())
                        .or_default()
                        .insert(key.clone());
                }
                rows.entry(id)
                    .or_default()
                    .entry(key)
                    .and_modify(|previous| *previous = previous.max(weight))
                    .or_insert(weight);
            }
        }
        for candidate in chunk {
            candidate.tags = rows.remove(&candidate.id).unwrap_or_default();
            candidate.recording_tags = recording_tags.remove(&candidate.id).unwrap_or_default();
        }
    }
    Ok(())
}

pub(super) fn profile(
    candidates: &[Candidate],
    positive: &HashMap<String, f64>,
    negative: &HashMap<String, f64>,
) -> (Tags, Tags) {
    let max = positive.values().copied().fold(0.0, f64::max);
    let mut preferred = Tags::new();
    let mut disliked = Tags::new();
    for candidate in candidates {
        let affinity = positive
            .get(&candidate.id)
            .filter(|_| max > 0.0)
            .map_or(if candidate.familiar { 0.25 } else { 0.0 }, |weight| {
                weight / max
            });
        let penalty = negative.get(&candidate.id).copied().unwrap_or_default();
        for (tag, weight) in &candidate.tags {
            let like = weight * affinity * (1.0 - penalty);
            if like > 0.0 {
                let entry = preferred.entry(tag.clone()).or_default();
                *entry = entry.max(like);
            }
            if penalty > 0.0 {
                let entry = disliked.entry(tag.clone()).or_default();
                *entry = entry.max(weight * penalty);
            }
        }
    }
    (preferred, disliked)
}

pub(super) async fn neighbors(
    db: &mut SqliteConnection,
    seeds: &[String],
    limit: i64,
) -> Result<Vec<String>, AuthFailure> {
    let seeds = serde_json::to_string(seeds).map_err(|_| AuthFailure::Unavailable)?;
    Ok(sqlx::query_scalar(
        "WITH seed_tags AS (
             SELECT t.tag, max(t.weight) AS weight
             FROM json_each(?) j JOIN artist_tags t ON t.artist_id = j.value
             GROUP BY t.tag ORDER BY weight DESC, t.tag LIMIT 20
         ), nearest_artists AS (
             SELECT t.artist_id, sum(min(t.weight, s.weight)) AS overlap
             FROM seed_tags s JOIN artist_tags t ON t.tag = s.tag
             GROUP BY t.artist_id ORDER BY overlap DESC, t.artist_id LIMIT 40
         ), tracks AS (
             SELECT c.recording_id, max(a.overlap) AS overlap
             FROM nearest_artists a JOIN recommendation_credits c ON c.artist_id = a.artist_id
             JOIN recordings r ON r.id = c.recording_id AND r.merged_to IS NULL
             WHERE c.role = 'credited' GROUP BY c.recording_id
         )
         SELECT recording_id FROM tracks ORDER BY overlap DESC, recording_id LIMIT ?",
    )
    .bind(seeds)
    .bind(limit)
    .fetch_all(db)
    .await?)
}

pub(super) fn similarity(left: &Tags, right: &Tags) -> Option<f64> {
    if left.is_empty() || right.is_empty() {
        return None;
    }
    let tags: HashSet<_> = left.keys().chain(right.keys()).collect();
    let mut tags: Vec<_> = tags.into_iter().collect();
    tags.sort_unstable();
    let (intersection, union) = tags
        .into_iter()
        .fold((0.0, 0.0), |(sum_min, sum_max), tag| {
            let l = left.get(tag).copied().unwrap_or_default();
            let r = right.get(tag).copied().unwrap_or_default();
            (sum_min + l.min(r), sum_max + l.max(r))
        });
    (union > 0.0).then(|| intersection / union)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weighted_jaccard_distinguishes_missing_and_disjoint_tags() {
        let synth = Tags::from([("synth".into(), 1.0), ("pop".into(), 0.5)]);
        let pop = Tags::from([("pop".into(), 1.0)]);
        let jazz = Tags::from([("jazz".into(), 1.0)]);
        assert_eq!(similarity(&synth, &pop), Some(0.25));
        assert_eq!(similarity(&synth, &jazz), Some(0.0));
        assert_eq!(similarity(&synth, &Tags::new()), None);
    }
}
