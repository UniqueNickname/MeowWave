//! Thematic playlist templates and candidate predicate matching.

use meowwave_native_music::catalog_snapshot::signals::AudioFeatures;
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
                            | "measurement"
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
                measurement: value
                    .get("measurement")
                    .map(Measurement::parse)
                    .transpose()?,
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

#[derive(Clone, Copy, Debug)]
pub(crate) enum Measurement {
    EnergyHigh,
    EnergyLow,
    Instrumental,
}

impl Measurement {
    fn parse(value: &Value) -> Result<Self, AuthFailure> {
        match value.as_str() {
            Some("energy_high") => Ok(Self::EnergyHigh),
            Some("energy_low") => Ok(Self::EnergyLow),
            Some("instrumental") => Ok(Self::Instrumental),
            _ => Err(AuthFailure::Unavailable),
        }
    }

    fn matches(self, features: &AudioFeatures) -> Option<bool> {
        match self {
            Self::EnergyHigh => features.energy.map(|energy| energy >= 0.8),
            Self::EnergyLow => features.energy.map(|energy| energy <= 0.25),
            Self::Instrumental => features
                .instrumentalness
                .map(|instrumental| instrumental >= 0.9),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ThemeMatch {
    Tagged,
    Measured,
    Missing,
    Rejected,
}

#[cfg(test)]
pub(crate) fn matches(predicate: &Predicate, candidate: &Candidate) -> bool {
    matches!(assess(predicate, candidate, None), ThemeMatch::Tagged)
}

pub(crate) fn assess(
    predicate: &Predicate,
    candidate: &Candidate,
    features: Option<&AudioFeatures>,
) -> ThemeMatch {
    let date = candidate.first_date.as_deref();
    let year = date
        .and_then(|date| date.parse::<jiff::civil::Date>().ok())
        .map(|date| i64::from(date.year()));
    let needs_date =
        predicate.decade.is_some() || predicate.min_year.is_some() || predicate.max_year.is_some();
    if needs_date && year.is_none() {
        return ThemeMatch::Missing;
    }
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
        return ThemeMatch::Rejected;
    }
    let tagged = |tag: &String| candidate.tags.get(tag).is_some_and(|weight| *weight > 0.0);
    if predicate.excluded_tags.iter().any(tagged) {
        return ThemeMatch::Rejected;
    }
    if !predicate.tags_any.is_empty() && !predicate.tags_any.iter().any(tagged) {
        return if candidate.tags.is_empty() {
            ThemeMatch::Missing
        } else {
            ThemeMatch::Rejected
        };
    }
    let direct = predicate
        .recording_tags_any
        .iter()
        .any(|tag| candidate.recording_tags.contains(tag));
    if direct {
        return ThemeMatch::Tagged;
    }
    if let Some(rule) = predicate.measurement {
        return match features.and_then(|features| rule.matches(features)) {
            Some(true) => ThemeMatch::Measured,
            Some(false) => ThemeMatch::Rejected,
            None => ThemeMatch::Missing,
        };
    }
    if !predicate.recording_tags_any.is_empty() {
        return if candidate.recording_tags.is_empty() {
            ThemeMatch::Missing
        } else {
            ThemeMatch::Rejected
        };
    }
    if needs_date || !predicate.tags_any.is_empty() {
        ThemeMatch::Tagged
    } else {
        ThemeMatch::Rejected
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_measurement_keeps_zero_distinct_from_missing() {
        let known = AudioFeatures {
            energy: Some(0.0),
            instrumentalness: Some(0.95),
            ..Default::default()
        };
        assert_eq!(Measurement::EnergyLow.matches(&known), Some(true));
        assert_eq!(Measurement::EnergyHigh.matches(&known), Some(false));
        assert_eq!(Measurement::Instrumental.matches(&known), Some(true));
        assert_eq!(
            Measurement::EnergyLow.matches(&AudioFeatures::default()),
            None
        );
        assert!(Measurement::parse(&Value::String("random_genre".into())).is_err());
    }
}
