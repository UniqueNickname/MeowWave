//! Exact IDs never cross provider boundaries. Free-text results retain the configured order.
use super::*;
use crate::metadata::{netease, source::metadata_order};
use meowwave_native_music::provider_registry::central::SourceId;
use tokio::time::timeout;

pub(super) async fn netease_page(
    catalog: &Catalog,
    scope: Scope,
    id: &str,
) -> Result<DiscoveryResult, MetadataError> {
    if !netease::entity(scope).is_some_and(|kind| kind.number(id).is_some()) {
        return Err(MetadataError::Invalid);
    }
    let provider = catalog.netease.as_ref().ok_or(MetadataError::Unavailable)?;
    provider
        .discover(&DiscoveryQuery {
            scope,
            id: Some(id.into()),
            q: None,
            offset: 0,
        })
        .await
}

pub(in crate::catalog) async fn resolve(
    catalog: &Catalog,
    query: DiscoveryQuery,
) -> Result<DiscoveryResult, MetadataError> {
    if let Some(id) = query.id.as_deref() {
        if id.starts_with("ne-") {
            if query.q.is_some() || query.offset != 0 {
                return Err(MetadataError::Invalid);
            }
            return netease_page(catalog, query.scope, id).await;
        }
        query.validate()?;
        let provider = catalog
            .discovery
            .as_ref()
            .ok_or(MetadataError::Unavailable)?;
        if matches!(query.scope, Scope::RecordingAliases) {
            let track =
                aliases::resolve(&catalog.database, provider, catalog.metadata.as_ref(), id)
                    .await?;
            return Ok(DiscoveryResult {
                tracks: vec![track],
                ..Default::default()
            });
        }
        return provider.discover(query).await;
    }
    query.validate()?;
    let mut candidates = Vec::new();
    if catalog.discovery.is_some()
        && (query.offset == 0 || matches!(query.scope, Scope::All | Scope::Recording))
    {
        candidates.push(SourceId::Deezer);
    }
    if catalog.netease.is_some() {
        candidates.push(SourceId::Netease);
    }
    let order = metadata_order(&catalog.database, candidates).await;
    if crate::metadata::debug_enabled() {
        eprintln!(
            "Metadata discovery: scope={:?} stage=plan providers={order:?} offset={}",
            query.scope, query.offset
        );
    }
    if order.is_empty() {
        return Err(MetadataError::Unavailable);
    }
    let first = order[0];
    let netease = async {
        if !order.contains(&SourceId::Netease) {
            return None;
        }
        let provider = catalog.netease.as_ref()?;
        let seconds = if first == SourceId::Netease { 12 } else { 6 };
        Some(
            timeout(Duration::from_secs(seconds), provider.discover(&query))
                .await
                .unwrap_or(Err(MetadataError::Unavailable)),
        )
    };
    let deezer = async {
        if !order.contains(&SourceId::Deezer) {
            return None;
        }
        let provider = catalog.discovery.as_ref()?;
        let seconds = if first == SourceId::Deezer { 15 } else { 4 };
        Some(
            timeout(
                Duration::from_secs(seconds),
                provider.discover(query.clone()),
            )
            .await
            .unwrap_or(Err(MetadataError::Unavailable)),
        )
    };
    let (nc, dz) = tokio::join!(netease, deezer);
    if crate::metadata::debug_enabled() {
        for (name, outcome) in [("netease", &nc), ("deezer", &dz)] {
            match outcome {
                Some(Ok(result)) => eprintln!("Metadata discovery: stage=provider source={name} artists={} albums={} tracks={} partial={}", result.artists.len(),result.albums.len(),result.tracks.len(),result.partial),
                Some(Err(error)) => eprintln!("Metadata discovery: stage=provider source={name} error={error}"),
                None => {}
            }
        }
    }
    if first == SourceId::Netease {
        merge(nc, dz)
    } else {
        merge(dz, nc)
    }
}

fn merge(
    first: Option<Result<DiscoveryResult, MetadataError>>,
    second: Option<Result<DiscoveryResult, MetadataError>>,
) -> Result<DiscoveryResult, MetadataError> {
    match (first, second) {
        (Some(Ok(mut a)), Some(Ok(b))) => {
            a.artists.extend(b.artists);
            a.albums.extend(b.albums);
            a.tracks.extend(b.tracks);
            a.next_offset = a.next_offset.or(b.next_offset);
            a.partial |= b.partial;
            Ok(a)
        }
        (Some(Ok(mut result)), Some(Err(_))) | (Some(Err(_)), Some(Ok(mut result))) => {
            result.partial = true;
            Ok(result)
        }
        (None, Some(value)) | (Some(value), _) => value,
        _ => Err(MetadataError::Unavailable),
    }
}

pub(in crate::catalog) fn origin(id: &str) -> &'static str {
    if DiscoveryEntity::Track.number(id).is_some() {
        "netease"
    } else {
        "deezer"
    }
}
