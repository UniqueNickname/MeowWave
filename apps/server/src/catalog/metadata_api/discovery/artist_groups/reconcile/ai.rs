//! AI fallback for artist identity: the program keeps the invariants, the
//! audit trail and the merge itself; the model only confirms or separates.
use super::*;

pub(super) async fn decide(catalog: &Catalog, a: &Node, b: &Node) -> Option<bool> {
    let settings = crate::ai::Settings::read(&catalog.database).await.ok()?;
    let source = |node: &Node| {
        groups::artist_source(&node.profiles[0].id)
            .map(|source| format!("{source:?}"))
            .unwrap_or_default()
    };
    crate::ai::decisions::artist(
        &catalog.database,
        &settings,
        &a.profiles[0],
        &source(a),
        &b.profiles[0],
        &source(b),
    )
    .await
}

/// Record the AI judgment as evidence distinct from release proof, keeping
/// the programmatic pair set unchanged where a vote already exists.
pub(super) fn judged(evidence: &mut EdgeProofs, a: &Node, b: &Node) {
    for left in &a.profiles {
        for right in &b.profiles {
            if !evidence
                .iter()
                .any(|(l, r, _)| l == &left.id && r == &right.id)
            {
                evidence.push((
                    left.id.clone(),
                    right.id.clone(),
                    proof::Proof {
                        method: artist_evidence::Evidence::AiJudged,
                        support: proof::Support::ShortReleases,
                        editions: Vec::new(),
                    },
                ));
            }
        }
    }
}
