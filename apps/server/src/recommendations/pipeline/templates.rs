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
                        "decade" | "min_year" | "max_year" | "tags_any"
                    )
                })
            })
            .unwrap_or(true);
        if unknown {
            return Err(AuthFailure::Unavailable);
        }
        let tags_any = match value.get("tags_any") {
            Some(tags) => tags
                .as_array()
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
                .collect::<Result<Vec<_>, _>>()?,
            None => Vec::new(),
        };
        templates.push(Template {
            id,
            version,
            title_key,
            predicate: Predicate {
                decade: value.get("decade").and_then(Value::as_i64),
                min_year: value.get("min_year").and_then(Value::as_i64),
                max_year: value.get("max_year").and_then(Value::as_i64),
                tags_any,
            },
            size: usize::try_from(size).map_err(|_| AuthFailure::Unavailable)?,
            min_candidates: usize::try_from(min_candidates)
                .map_err(|_| AuthFailure::Unavailable)?,
        });
    }
    Ok(templates)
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
    predicate.decade.is_some()
        || predicate.min_year.is_some()
        || predicate.max_year.is_some()
        || !predicate.tags_any.is_empty()
}
