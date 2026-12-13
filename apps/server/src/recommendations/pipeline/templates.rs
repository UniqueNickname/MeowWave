//! Thematic playlist templates and candidate predicate matching.

use serde_json::Value;
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

use super::{decade_of, Candidate, Predicate, Template};

pub(crate) async fn templates(
    database: &mut SqliteConnection,
) -> Result<Vec<Template>, AuthFailure> {
    let rows: Vec<(String, String, String, String, i64, i64)> = sqlx::query_as(
        "SELECT id, version, title_key, predicate, size, min_candidates
         FROM recommendation_templates ORDER BY id",
    )
    .fetch_all(&mut *database)
    .await?;
    let mut templates = Vec::new();
    for (id, version, title_key, predicate, size, min_candidates) in rows {
        let value: Value =
            serde_json::from_str(&predicate).map_err(|_| AuthFailure::Unavailable)?;
        let unknown = value
            .as_object()
            .map(|map| {
                map.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "decade"
                            | "min_year"
                            | "max_year"
                            | "tags_any"
                            | "recording_tags_any"
                            | "excluded_tags"
                            | "preferred_tags"
                    )
                })
            })
            .unwrap_or(true);
        if unknown {
            return Err(AuthFailure::Unavailable);
        }
        templates.push(Template {
            id,
            version,
            title_key,
            predicate: Predicate {
                decade: value.get("decade").and_then(Value::as_i64),
                min_year: value.get("min_year").and_then(Value::as_i64),
                max_year: value.get("max_year").and_then(Value::as_i64),
                tags_any: read_tags(&value, "tags_any")?,
                recording_tags_any: read_tags(&value, "recording_tags_any")?,
                excluded_tags: read_tags(&value, "excluded_tags")?,
                preferred_tags: read_tags(&value, "preferred_tags")?,
            },
            size: usize::try_from(size).map_err(|_| AuthFailure::Unavailable)?,
            min_candidates: usize::try_from(min_candidates)
                .map_err(|_| AuthFailure::Unavailable)?,
        });
    }
    Ok(templates)
}

fn read_tags(value: &Value, key: &str) -> Result<Vec<String>, AuthFailure> {
    let Some(tags) = value.get(key) else {
        return Ok(Vec::new());
    };
    tags.as_array()
        .ok_or(AuthFailure::Unavailable)?
        .iter()
        .map(|tag| {
            let tag = tag.as_str().ok_or(AuthFailure::Unavailable)?;
            let key = crate::catalog::search_key(tag);
            if key.is_empty() {
                return Err(AuthFailure::Unavailable);
            }
            Ok(key)
        })
        .collect()
}

pub(crate) fn matches(predicate: &Predicate, candidate: &Candidate) -> bool {
    let date = candidate.first_date.as_deref();
    let year = date.and_then(|date| date.get(..4)?.parse::<i64>().ok());
    if predicate
        .decade
        .is_some_and(|decade| date.and_then(decade_of) != Some(decade))
        || predicate
            .min_year
            .is_some_and(|min| year.is_none_or(|year| year < min))
        || predicate
            .max_year
            .is_some_and(|max| year.is_none_or(|year| year > max))
    {
        return false;
    }
    if !predicate.tags_any.is_empty()
        && !predicate
            .tags_any
            .iter()
            .any(|tag| candidate.tags.get(tag).is_some_and(|weight| *weight > 0.0))
    {
        return false;
    }
    if (!predicate.recording_tags_any.is_empty()
        && !predicate
            .recording_tags_any
            .iter()
            .any(|tag| candidate.recording_tags.contains(tag)))
        || predicate
            .excluded_tags
            .iter()
            .any(|tag| candidate.tags.get(tag).is_some_and(|weight| *weight > 0.0))
    {
        return false;
    }
    predicate.decade.is_some()
        || predicate.min_year.is_some()
        || predicate.max_year.is_some()
        || !predicate.tags_any.is_empty()
        || !predicate.recording_tags_any.is_empty()
}

pub(crate) fn template_match(predicate: &Predicate, candidate: &Candidate) -> f64 {
    if predicate.preferred_tags.is_empty() {
        return 1.0;
    }
    let preferred = predicate
        .preferred_tags
        .iter()
        .filter(|tag| candidate.tags.get(*tag).is_some_and(|weight| *weight > 0.0))
        .count();
    0.5 + 0.5 * preferred as f64 / predicate.preferred_tags.len() as f64
}
