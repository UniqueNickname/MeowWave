//! Diagnostic projections are bounded and do not expose IDs, seeds, or vectors.
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};

use crate::recommendations::pipeline::ScoringSource;

#[derive(Serialize)]
pub(in crate::recommendations) struct CandidateCounts {
    retrieved: Option<usize>,
    eligible: Option<usize>,
    selected: usize,
    rejections: Option<Rejections>,
}

#[derive(Serialize)]
struct Rejections {
    failed_eligibility: usize,
    not_selected: usize,
}

impl CandidateCounts {
    pub(in crate::recommendations) fn ranked(
        retrieved: usize,
        eligible: usize,
        selected: usize,
    ) -> Self {
        Self {
            retrieved: Some(retrieved),
            eligible: Some(eligible),
            selected,
            rejections: Some(Rejections {
                failed_eligibility: retrieved - eligible,
                not_selected: eligible - selected,
            }),
        }
    }

    pub(in crate::recommendations) fn publication(selected: usize) -> Self {
        Self {
            retrieved: None,
            eligible: None,
            selected,
            rejections: None,
        }
    }
}

pub(in crate::recommendations) fn scoring_mix<'a>(
    sources: impl IntoIterator<Item = &'a ScoringSource>,
) -> Value {
    let (mut denominator, mut metadata, mut tags) = (0, 0, 0);
    let mut spaces = BTreeMap::new();
    for source in sources {
        denominator += 1;
        match source {
            ScoringSource::Metadata => metadata += 1,
            ScoringSource::Tags => tags += 1,
            ScoringSource::Embedding { model_id, version } => {
                *spaces.entry((model_id, version)).or_insert(0) += 1;
            }
        }
    }
    let embedding: Vec<_> = spaces
        .into_iter()
        .map(|((model_id, version), count)| {
            json!({"model_id":model_id,"version":version,"count":count})
        })
        .collect();
    json!({"denominator":denominator,"metadata":metadata,"tags":tags,"embedding":embedding})
}

pub(super) fn catalog_probe_status(timeout: bool, observed: Option<Value>) -> Value {
    observed.unwrap_or_else(|| json!({"status": if timeout { "timeout" } else { "unavailable" }}))
}

pub(in crate::recommendations) fn embedding_coverage(
    candidates: &[crate::recommendations::Candidate],
) -> Value {
    let mut spaces = BTreeMap::new();
    let mut compatible = 0;
    for entry in candidates {
        if let (Some((model_id, version)), Some(_)) =
            (&entry.embedding_version, &entry.embedding_vector)
        {
            *spaces.entry((model_id, version)).or_insert(0) += 1;
            compatible += 1;
        }
    }
    let groups: Vec<_> = spaces.into_iter().map(|((model_id, version), count)| {
        json!({"model_id":model_id,"version":version,"count":count})
    }).collect();
    json!({"population":"retrieved_candidates","denominator":candidates.len(),
           "compatible":compatible,"without_compatible_vector":candidates.len()-compatible,
           "by_model":groups})
}
