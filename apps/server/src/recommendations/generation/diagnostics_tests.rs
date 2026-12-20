use super::diagnostics::{catalog_probe_status, scoring_mix, CandidateCounts};
use crate::recommendations::pipeline::ScoringSource;
use serde_json::json;

#[test]
fn counts_use_the_population_actually_seen_at_each_stage() {
    assert_eq!(
        serde_json::to_value(CandidateCounts::ranked(15, 9, 5)).unwrap(),
        json!({"retrieved":15,"eligible":9,"selected":5,
               "rejections":{"failed_eligibility":6,"not_selected":4}})
    );
    assert_eq!(
        serde_json::to_value(CandidateCounts::publication(5)).unwrap(),
        json!({"retrieved":null,"eligible":null,"selected":5,"rejections":null})
    );
}

#[test]
fn selected_scoring_mix_keeps_model_versions_separate_and_uses_real_denominator() {
    let embedding = |version: &str| ScoringSource::Embedding {
        model_id: "approved".into(),
        version: version.into(),
    };
    let selected = [
        ScoringSource::Metadata,
        ScoringSource::Tags,
        embedding("2"),
        embedding("1"),
        embedding("2"),
    ];
    assert_eq!(
        scoring_mix(&selected),
        json!({
            "denominator":5,"metadata":1,"tags":1,
            "embedding":[{"model_id":"approved","version":"1","count":1},
                         {"model_id":"approved","version":"2","count":2}]
        })
    );
    assert_eq!(scoring_mix([])["denominator"], 0);
}

#[test]
fn optional_probe_distinguishes_timeout_from_unavailable() {
    assert_eq!(
        catalog_probe_status(true, None),
        json!({"status":"timeout"})
    );
    assert_eq!(
        catalog_probe_status(false, None),
        json!({"status":"unavailable"})
    );
    let observed = json!({"status":"observed","requested":3,"feature_rows":2});
    assert_eq!(
        catalog_probe_status(false, Some(observed.clone())),
        observed
    );
}
