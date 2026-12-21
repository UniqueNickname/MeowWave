//! Shared, bounded run evidence. Optional catalog observations are read-only
//! and deliberately do not affect ranking or create catalog identities.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::{path::Path, time::Duration};

use meowwave_native_music::catalog_snapshot::{
    signals::{
        AudioFeatures, CandidateLimit, Confidence, RecordingRef, SignalKind, SignalProvider,
        SnapshotSignals, MAX_FEATURE_BATCH,
    },
    Snapshot,
};
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use tokio::sync::Semaphore;
use uuid::Uuid;

use super::pipeline::ScoringSource;
use crate::auth::AuthFailure;

pub(super) mod diagnostics;

static PROBES: Semaphore = Semaphore::const_new(2);
const CATALOG_BUDGET: Duration = Duration::from_millis(350);
const CANDIDATES_PER_GENERATION: usize = 64;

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

pub(super) async fn catalog_evidence(db: &mut SqliteConnection, ids: Vec<String>) -> Value {
    let Some(root) = crate::catalog::recommendation_snapshot_root() else {
        return json!({"status": "no_signals"});
    };
    let Ok(_permit) = PROBES.try_acquire() else {
        return json!({"status": "unavailable"});
    };
    let mut seen = HashSet::new();
    let ids: Vec<_> = ids
        .into_iter()
        .take(1_000)
        .filter_map(|id| id.parse::<Uuid>().ok())
        .filter(|id| seen.insert(*id))
        .take(MAX_FEATURE_BATCH)
        .collect();
    let work = async {
        let mut snapshot = Snapshot::open(&root).await?;
        let generation = snapshot.id.clone();
        let links = crate::catalog::verified_recommendation_links(db, &ids)
            .await
            .ok()?;
        let values: Vec<_> = ids.iter().map(Uuid::to_string).collect();
        let evidence = inspect(&mut snapshot, &values, &links).await;
        Some(evidence.unwrap_or_else(|| json!({"status": "unavailable", "generation": generation})))
    };
    match tokio::time::timeout(CATALOG_BUDGET, work).await {
        Ok(observed) => diagnostics::catalog_probe_status(false, observed),
        Err(_) => diagnostics::catalog_probe_status(true, None),
    }
}

/// Read-only measured evidence for thematic rules. Cap verified lookups per
/// generation, use one pinned dataset revision and fail closed on timeout.
pub(super) async fn thematic_measurements<'a>(
    db: &mut SqliteConnection,
    candidates: impl Iterator<Item = &'a str>,
) -> HashMap<String, AudioFeatures> {
    let root = crate::catalog::recommendation_snapshot_root();
    thematic_measurements_at(db, candidates, root.as_deref()).await
}

async fn thematic_measurements_at<'a>(
    db: &mut SqliteConnection,
    candidates: impl Iterator<Item = &'a str>,
    root: Option<&Path>,
) -> HashMap<String, AudioFeatures> {
    let Some(root) = root else {
        return HashMap::new();
    };
    let Ok(_permit) = PROBES.try_acquire() else {
        return HashMap::new();
    };
    let work = async {
        let mut snapshot = Snapshot::open(root).await?;
        let generation = snapshot.id.clone();
        let raw = serde_json::to_string(&candidates.collect::<Vec<_>>()).ok()?;
        // Screen only, not proof: the canonical verifier still rejects
        // provisional identities, conflicts and invalid keys.
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT j.value FROM json_each(?) j WHERE EXISTS (
                SELECT 1 FROM catalog_external_ids e WHERE e.provider='spotify'
                  AND e.entity_kind='recording' AND e.recording_id=j.value AND e.verified=1
             ) ORDER BY CAST(j.key AS INTEGER) LIMIT 96",
        )
        .bind(raw)
        .fetch_all(&mut *db)
        .await
        .ok()?;
        let mut result = HashMap::new();
        for batch in ids.chunks(MAX_FEATURE_BATCH) {
            let keys: Vec<_> = batch.iter().filter_map(|id| id.parse().ok()).collect();
            let links = crate::catalog::verified_recommendation_links(db, &keys)
                .await
                .ok()?;
            let refs: Vec<_> = batch.iter().map(|id| RecordingRef::canonical(id)).collect();
            let mut reader =
                SnapshotSignals::new(&mut snapshot, |id| links.get(id).map(String::as_str));
            let features = reader.features(&refs).await.ok()?;
            for (id, observation) in batch.iter().zip(features) {
                if let Some(row) = observation.filter(|row| {
                    row.provenance.dataset_revision == generation
                        && row.provenance.confidence == Confidence::VerifiedCanonicalLink
                        && row.provenance.space.kind == SignalKind::RawAudioFeatures
                }) {
                    result.insert(id.clone(), row.value);
                }
            }
        }
        Some(result)
    };
    tokio::time::timeout(CATALOG_BUDGET, work)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

async fn inspect(
    snapshot: &mut Snapshot,
    ids: &[String],
    links: &std::collections::BTreeMap<String, String>,
) -> Option<Value> {
    let generation = snapshot.id.clone();
    let refs: Vec<_> = ids
        .iter()
        .take(MAX_FEATURE_BATCH)
        .map(|id| RecordingRef::canonical(id))
        .collect();
    let mut reader = SnapshotSignals::new(snapshot, |id| links.get(id).map(String::as_str));
    let features = reader.features(&refs).await.ok()?;
    let candidates = if let Some(seed) = refs.iter().find(|item| match item {
        RecordingRef::Canonical(id) => links.contains_key(*id),
        _ => false,
    }) {
        reader
            .candidates(*seed, CandidateLimit::new(CANDIDATES_PER_GENERATION).ok()?)
            .await
            .ok()?
    } else {
        Vec::new()
    };
    if features
        .iter()
        .flatten()
        .any(|f| f.provenance.dataset_revision != generation)
        || candidates
            .iter()
            .any(|c| c.provenance.dataset_revision != generation)
    {
        return None;
    }
    let present = features.iter().flatten().count();
    Some(json!({
        "status": if links.is_empty() { "missing_link" } else if present == 0 { "missing_features" } else { "observed" },
        "generation": generation,
        "requested": refs.len(),
        "verified_links": links.len(),
        "feature_rows": present,
        "artist_context_rows": candidates.len(),
    }))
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
        catalog_evidence(db, items.iter().map(|item| item.id.clone()).collect()).await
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
mod tests;

#[cfg(test)]
mod diagnostics_tests;

#[cfg(test)]
mod history_tests;
