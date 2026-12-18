//! Small, versioned policy controls; no input can admit a model or relax a hard filter.
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    pub(crate) novelty_percent: u8,
    pub(crate) preference_percent: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tuning {
    pub(crate) daily: Policy,
    pub(crate) thematic: Policy,
    pub(crate) daily_tag_match_percent: u8,
}

impl Default for Tuning {
    fn default() -> Self {
        let neutral = Policy {
            novelty_percent: 100,
            preference_percent: 100,
        };
        Self {
            daily: neutral,
            thematic: neutral,
            daily_tag_match_percent: 8,
        }
    }
}

impl Tuning {
    pub(crate) fn validate(self) -> Result<Self, AuthFailure> {
        let bounded = |value| (75..=125).contains(&value);
        if !(8..=16).contains(&self.daily_tag_match_percent)
            || [self.daily, self.thematic].iter().any(|policy| {
                !bounded(policy.novelty_percent) || !bounded(policy.preference_percent)
            })
        {
            return Err(AuthFailure::Validation);
        }
        Ok(self)
    }
}

pub(crate) async fn read(db: &mut SqliteConnection) -> Result<(i64, Tuning), AuthFailure> {
    let row: Option<(i64, Option<String>)> = sqlx::query_as(
        "SELECT version,config FROM recommendation_ranking_tuning WHERE singleton=1",
    )
    .fetch_optional(db)
    .await?;
    match row {
        Some((version, Some(config))) => {
            let config: Tuning =
                serde_json::from_str(&config).map_err(|_| AuthFailure::Unavailable)?;
            Ok((version, config.validate()?))
        }
        Some((version, None)) => Ok((version, Tuning::default())),
        None => Err(AuthFailure::Unavailable),
    }
}

pub(crate) async fn write(
    db: &mut SqliteConnection,
    expected: i64,
    config: Option<Tuning>,
) -> Result<i64, AuthFailure> {
    if expected < 0 {
        return Err(AuthFailure::Validation);
    }
    let value = config
        .map(|value| {
            serde_json::to_string(&value.validate()?).map_err(|_| AuthFailure::Unavailable)
        })
        .transpose()?;
    sqlx::query_scalar(
        "UPDATE recommendation_ranking_tuning SET version=version+1,config=?
         WHERE singleton=1 AND version=? RETURNING version",
    )
    .bind(value)
    .bind(expected)
    .fetch_optional(db)
    .await?
    .ok_or(AuthFailure::SyncConflict)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tuning_cannot_weaken_similarity_admission_or_control_embeddings() {
        let mut change = Tuning {
            daily_tag_match_percent: 7,
            ..Tuning::default()
        };
        assert!(change.validate().is_err());
        change.daily_tag_match_percent = 11;
        change.thematic.novelty_percent = 126;
        assert!(change.validate().is_err());
        change.thematic.novelty_percent = 120;
        assert!(change.validate().is_ok());
        let mut payload = serde_json::to_value(change).unwrap();
        payload["embedding_threshold"] = serde_json::json!(0.01);
        assert!(serde_json::from_value::<Tuning>(payload).is_err());
    }
}
