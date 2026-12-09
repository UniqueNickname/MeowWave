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
                map.keys()
                    .any(|key| key != "decade" && key != "min_year" && key != "max_year")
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
            },
            size: usize::try_from(size).map_err(|_| AuthFailure::Unavailable)?,
            min_candidates: usize::try_from(min_candidates)
                .map_err(|_| AuthFailure::Unavailable)?,
        });
    }
    Ok(templates)
}

pub(crate) fn matches(predicate: &Predicate, candidate: &Candidate) -> bool {
    let Some(decade) = predicate.decade else {
        return false;
    };
    candidate.first_date.as_deref().and_then(decade_of) == Some(decade)
}
