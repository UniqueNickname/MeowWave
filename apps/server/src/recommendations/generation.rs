//! Shared, bounded run evidence; recommendations use the canonical catalog.
use super::{audio_features::AudioFeatures, pipeline::ScoringSource};
use crate::auth::AuthFailure;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use std::collections::{BTreeSet, HashMap};
pub(super) mod diagnostics;

pub(super) fn model_spaces<'a>(
    sources: impl IntoIterator<Item = &'a ScoringSource>,
) -> Vec<(&'a str, &'a str)> {
    sources
        .into_iter()
        .filter_map(|source| match source {
            ScoringSource::Embedding { model_id, version } => {
                Some((model_id.as_str(), version.as_str()))
            }
            _ => None,
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(super) fn thematic_measurements() -> HashMap<String, AudioFeatures> {
    // No measured feature source is configured. Rules fall back to tags.
    HashMap::new()
}

pub(super) async fn release_revision(db: &mut SqliteConnection) -> Result<i64, AuthFailure> {
    Ok(
        sqlx::query_scalar(
            "SELECT revision FROM recommendation_release_revision WHERE singleton=1",
        )
        .fetch_one(db)
        .await?,
    )
}

pub(super) async fn profile_revision(
    db: &mut SqliteConnection,
    owner: &str,
) -> Result<Option<i64>, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT version FROM taste_profiles WHERE user_id=? AND config_version IN (?, 'listening-v2')",
    )
    .bind(owner)
    .bind(crate::sync::TASTE_CONFIG_VERSION)
    .fetch_optional(db)
    .await?)
}

pub(super) async fn stream_evidence(
    db: &mut SqliteConnection,
    owner: &str,
    items: &[super::Candidate],
) -> Result<Value, AuthFailure> {
    item_evidence(db, owner, items, true).await
}

pub(super) async fn item_evidence(
    db: &mut SqliteConnection,
    owner: &str,
    items: &[super::Candidate],
    probe_catalog: bool,
) -> Result<Value, AuthFailure> {
    if items.len() > 50 {
        return Err(AuthFailure::Unavailable);
    }
    let profile = profile_revision(db, owner).await?;
    let revision = release_revision(db).await?;
    let catalog = if probe_catalog {
        json!({"status":"no_signals"})
    } else {
        json!({"status":"deferred_to_scheduled_archive"})
    };
    Ok(json!({
        "profile_version": profile,
        "config_version": super::CONFIG_VERSION,
        "release_catalog_revision": revision,
        "model_spaces": model_spaces(items.iter().map(|item| &item.scoring_source)),
        "selected_scoring": diagnostics::scoring_mix(items.iter().map(|item| &item.scoring_source)),
        "catalog": catalog,
    }))
}

#[cfg(test)]
mod diagnostics_tests;

#[cfg(test)]
mod history_tests;
