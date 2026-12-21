//! Temporary, opt-in diagnostics. No query strings, local IDs or payloads.
use super::*;

fn safe(id: &str) -> &str {
    if id.len() <= 100
        && id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
        && groups::artist_source(id).is_some()
    {
        id
    } else {
        "<invalid>"
    }
}

fn ids(node: &Node) -> Vec<&str> {
    node.profiles.iter().map(|item| safe(&item.id)).collect()
}

pub(super) fn error_code(error: &MetadataError) -> &'static str {
    match error {
        MetadataError::Invalid => "invalid",
        MetadataError::Unavailable => "unavailable",
        MetadataError::InvalidResponse => "invalid_response",
        MetadataError::Busy => "provider_busy",
        MetadataError::RateLimited | MetadataError::RetryAfter(_) => "provider_rate_limited",
        MetadataError::Cache(_) => "catalog_unavailable",
    }
}

pub(super) fn skipped(reason: &str) {
    if crate::metadata::debug_enabled() {
        eprintln!("Artist identity: stage=plan outcome={reason}");
    }
}

pub(super) fn edge(
    a: &Node,
    b: &Node,
    result: &Result<Result<Assessment, AuthFailure>, tokio::time::error::Elapsed>,
    duration: Duration,
) {
    if crate::metadata::debug_enabled() {
        let (outcome, proofs) = match result {
            Ok(Ok(Assessment::Proven(proofs))) => ("proven", proofs.len()),
            Ok(Ok(Assessment::Separate)) => ("separate", 0),
            Ok(Ok(Assessment::Unavailable)) => ("provider_unavailable", 0),
            Ok(Err(_)) => ("catalog_unavailable", 0),
            Err(_) => ("deadline", 0),
        };
        eprintln!(
            "Artist identity: stage=compare providers={:?}/{:?} ids={:?}/{:?} outcome={outcome} proofs={proofs} elapsed_ms={}",
            a.sources,
            b.sources,
            ids(a),
            ids(b),
            duration.as_millis(),
        );
    }
}

pub(super) fn profile(a: &DiscoveryArtist, b: &DiscoveryArtist, outcome: &str) {
    if crate::metadata::debug_enabled() {
        eprintln!(
            "Artist identity: stage=profile ids={:?}/{:?} outcome={outcome}",
            safe(&a.id),
            safe(&b.id),
        );
    }
}

pub(super) fn selection(
    reported: &mut usize,
    nodes: &[Node],
    part: &[usize],
    rival: &[usize],
    outcome: &str,
) {
    if *reported < 16 && crate::metadata::debug_enabled() {
        *reported += 1;
        let ids_for = |indices: &[usize]| {
            indices
                .iter()
                .flat_map(|&index| ids(&nodes[index]))
                .collect::<Vec<_>>()
        };
        eprintln!(
            "Artist identity: stage=selection ids={:?} competing={:?} outcome={outcome}",
            ids_for(part),
            ids_for(rival),
        );
    }
}
