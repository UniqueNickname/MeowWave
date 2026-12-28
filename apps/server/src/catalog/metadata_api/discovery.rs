//! Exact IDs never cross provider boundaries. Free-text results retain the configured order.
use super::*;
use crate::metadata::{bandcamp, netease, source::metadata_order};
use meowwave_native_music::discovery_id::ScopedProvider;
use meowwave_native_music::provider_registry::central::SourceId;
use tokio::time::timeout;

mod artist_groups;
pub(in crate::catalog) mod artist_page_cache;
mod group_page;
pub(super) mod import_artist;
mod release_presentation;
mod release_recording_pairs;
mod search_albums;

async fn bandcamp_page(
    catalog: &Catalog,
    scope: Scope,
    id: &str,
) -> Result<DiscoveryResult, MetadataError> {
    if !bandcamp::entity(scope).is_some_and(|kind| kind.bandcamp_number(id).is_some()) {
        return Err(MetadataError::Invalid);
    }
    let provider = catalog
        .bandcamp
        .as_ref()
        .ok_or(MetadataError::Unavailable)?;
    provider
        .discover(&DiscoveryQuery {
            scope,
            id: Some(id.into()),
            q: None,
            offset: 0,
        })
        .await
}

async fn monochrome_page(
    catalog: &Catalog,
    query: &DiscoveryQuery,
) -> Result<DiscoveryResult, MetadataError> {
    let provider = catalog
        .monochrome
        .as_ref()
        .ok_or(MetadataError::Unavailable)?;
    provider.discover(query).await
}

async fn khinsider_page(
    catalog: &Catalog,
    query: &DiscoveryQuery,
) -> Result<DiscoveryResult, MetadataError> {
    let provider = catalog
        .khinsider
        .as_ref()
        .ok_or(MetadataError::Unavailable)?;
    provider.discover(query).await
}

pub(super) async fn scoped_page(
    catalog: &Catalog,
    scope: Scope,
    id: &str,
) -> Result<DiscoveryResult, MetadataError> {
    match netease::entity(scope).and_then(|kind| kind.scoped(id)) {
        Some(ScopedProvider::Bandcamp) => bandcamp_page(catalog, scope, id).await,
        Some(ScopedProvider::Netease) => netease_page(catalog, scope, id).await,
        Some(ScopedProvider::Monochrome) => {
            monochrome_page(
                catalog,
                &DiscoveryQuery {
                    scope,
                    id: Some(id.into()),
                    q: None,
                    offset: 0,
                },
            )
            .await
        }
        Some(ScopedProvider::Khinsider) => {
            khinsider_page(
                catalog,
                &DiscoveryQuery {
                    scope,
                    id: Some(id.into()),
                    q: None,
                    offset: 0,
                },
            )
            .await
        }
        None => Err(MetadataError::Invalid),
    }
}

async fn netease_page(
    catalog: &Catalog,
    scope: Scope,
    id: &str,
) -> Result<DiscoveryResult, MetadataError> {
    if !netease::entity(scope).is_some_and(|kind| kind.netease_number(id).is_some()) {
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

pub(super) async fn search_source(
    catalog: &Catalog,
    source: SourceId,
    query: DiscoveryQuery,
) -> Result<DiscoveryResult, MetadataError> {
    query.validate()?;
    match source {
        SourceId::Deezer => {
            catalog
                .discovery
                .as_ref()
                .ok_or(MetadataError::Unavailable)?
                .discover(query)
                .await
        }
        SourceId::Bandcamp => {
            catalog
                .bandcamp
                .as_ref()
                .ok_or(MetadataError::Unavailable)?
                .discover_with_budget(&query, Duration::from_secs(10))
                .await
        }
        SourceId::Netease => {
            catalog
                .netease
                .as_ref()
                .ok_or(MetadataError::Unavailable)?
                .discover(&query)
                .await
        }
        SourceId::Monochrome => monochrome_page(catalog, &query).await,
        SourceId::Khinsider => khinsider_page(catalog, &query).await,
        _ => Err(MetadataError::Invalid),
    }
}

pub(in crate::catalog) async fn resolve(
    catalog: &Catalog,
    query: DiscoveryQuery,
) -> Result<DiscoveryResult, MetadataError> {
    // The alias and exact-page paths must not carry the whole multi-provider
    // search future on their stack, and vice versa.
    if query.id.is_some() {
        Box::pin(resolve_exact(catalog, query)).await
    } else {
        Box::pin(resolve_search(catalog, query)).await
    }
}

async fn resolve_exact(
    catalog: &Catalog,
    query: DiscoveryQuery,
) -> Result<DiscoveryResult, MetadataError> {
    let id = query.id.as_deref().ok_or(MetadataError::Invalid)?;
    if matches!(query.scope, Scope::Artist) && query.q.is_none() && query.offset == 0 {
        if let Some(mut result) = Box::pin(group_page::page(catalog, id)).await? {
            let _ = artist_groups::attach_credit_routes(catalog, &mut result).await;
            return Ok(result);
        }
        if Uuid::parse_str(id).is_ok() {
            return Ok(DiscoveryResult::default());
        }
    }
    if id.starts_with("bc-")
        || id.starts_with("ne-")
        || id.starts_with("mc-")
        || id.starts_with("kh-")
    {
        if query.q.is_some() || query.offset != 0 {
            return Err(MetadataError::Invalid);
        }
        let mut result = Box::pin(scoped_page(catalog, query.scope, id)).await?;
        if matches!(query.scope, Scope::Release) {
            Box::pin(release_recording_pairs::attach(catalog, id, &mut result)).await;
        }
        let _ = artist_groups::attach_credit_routes(catalog, &mut result).await;
        return Ok(result);
    }
    query.validate()?;
    let provider = catalog
        .discovery
        .as_ref()
        .ok_or(MetadataError::Unavailable)?;
    if matches!(query.scope, Scope::RecordingAliases) {
        let track = Box::pin(aliases::resolve(
            &catalog.database,
            provider,
            catalog.metadata.as_ref(),
            id,
        ))
        .await?;
        let mut result = DiscoveryResult {
            tracks: vec![track],
            ..Default::default()
        };
        let _ = artist_groups::attach_credit_routes(catalog, &mut result).await;
        return Ok(result);
    }
    let release_id = matches!(query.scope, Scope::Release).then(|| id.to_owned());
    let mut result = Box::pin(provider.discover(query)).await?;
    if let Some(id) = release_id {
        Box::pin(release_recording_pairs::attach(catalog, &id, &mut result)).await;
    }
    let _ = artist_groups::attach_credit_routes(catalog, &mut result).await;
    Ok(result)
}

async fn resolve_search(
    catalog: &Catalog,
    query: DiscoveryQuery,
) -> Result<DiscoveryResult, MetadataError> {
    query.validate()?;
    let search_deadline = tokio::time::Instant::now() + Duration::from_secs(36);
    let url = query
        .q
        .as_deref()
        .is_some_and(|value| value.trim().starts_with("https://"));
    let mut candidates = Vec::new();
    if !url
        && catalog.discovery.is_some()
        && (query.offset == 0 || matches!(query.scope, Scope::All | Scope::Recording))
    {
        candidates.push(SourceId::Deezer);
    }
    if catalog.bandcamp.is_some() {
        candidates.push(SourceId::Bandcamp);
    }
    if !url && catalog.netease.is_some() {
        candidates.push(SourceId::Netease);
    }
    if !url && query.offset == 0 && catalog.monochrome.is_some() {
        candidates.push(SourceId::Monochrome);
    }
    if !url
        && query.offset == 0
        && matches!(query.scope, Scope::All | Scope::Release | Scope::Recording)
        && catalog.khinsider.is_some()
    {
        candidates.push(SourceId::Khinsider);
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
    let netease = Box::pin(async {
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
    });
    let bandcamp = Box::pin(async {
        if !order.contains(&SourceId::Bandcamp)
            || (query.offset != 0
                && (order.contains(&SourceId::Deezer) || order.contains(&SourceId::Netease)))
        {
            return None;
        }
        let provider = catalog.bandcamp.as_ref()?;
        let seconds = if first == SourceId::Bandcamp { 18 } else { 4 };
        Some(
            provider
                .discover_with_budget(&query, Duration::from_secs(seconds))
                .await,
        )
    });
    let deezer = Box::pin(async {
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
    });
    let monochrome = Box::pin(async {
        if !order.contains(&SourceId::Monochrome) {
            return None;
        }
        let seconds = if first == SourceId::Monochrome { 12 } else { 5 };
        Some(
            timeout(
                Duration::from_secs(seconds),
                monochrome_page(catalog, &query),
            )
            .await
            .unwrap_or(Err(MetadataError::Unavailable)),
        )
    });
    let khinsider = Box::pin(async {
        if !order.contains(&SourceId::Khinsider) {
            return None;
        }
        let seconds = if first == SourceId::Khinsider { 15 } else { 4 };
        Some(
            timeout(
                Duration::from_secs(seconds),
                khinsider_page(catalog, &query),
            )
            .await
            .unwrap_or(Err(MetadataError::Unavailable)),
        )
    });
    let (bc, nc, dz, mc, kh) = tokio::join!(bandcamp, netease, deezer, monochrome, khinsider);
    if crate::metadata::debug_enabled() {
        for (name, outcome) in [
            ("bandcamp", &bc),
            ("netease", &nc),
            ("deezer", &dz),
            ("monochrome", &mc),
            ("khinsider", &kh),
        ] {
            match outcome {
                Some(Ok(result)) => eprintln!("Metadata discovery: stage=provider source={name} artists={} albums={} tracks={} partial={}", result.artists.len(),result.albums.len(),result.tracks.len(),result.partial),
                Some(Err(error)) => eprintln!("Metadata discovery: stage=provider source={name} error={error}"),
                None => {}
            }
        }
    }
    let mut results = [
        (SourceId::Bandcamp, bc),
        (SourceId::Netease, nc),
        (SourceId::Deezer, dz),
        (SourceId::Monochrome, mc),
        (SourceId::Khinsider, kh),
    ];
    results.sort_by_key(|(id, _)| order.iter().position(|candidate| candidate == id));
    let mut result = results
        .into_iter()
        .filter_map(|(_, result)| result)
        .reduce(|first, next| merge(Some(first), Some(next)))
        .unwrap_or(Err(MetadataError::Unavailable))?;
    let enabled = if query.offset == 0 {
        order.as_slice()
    } else {
        &[]
    };
    let _ = Box::pin(artist_groups::identify(
        catalog,
        &mut result,
        enabled,
        query.q.as_deref(),
    ))
    .await;
    if matches!(query.scope, Scope::All | Scope::Release) && !url {
        Box::pin(search_albums::deduplicate_until(
            catalog,
            &mut result,
            search_deadline,
        ))
        .await;
    }
    Ok(result)
}

fn merge(
    first: Option<Result<DiscoveryResult, MetadataError>>,
    second: Option<Result<DiscoveryResult, MetadataError>>,
) -> Result<DiscoveryResult, MetadataError> {
    match (first, second) {
        (Some(Ok(mut a)), Some(Ok(b))) => {
            a.artists.extend(b.artists);
            a.artist_lookup_aliases.extend(b.artist_lookup_aliases);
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
    match DiscoveryEntity::Track.scoped(id) {
        Some(ScopedProvider::Bandcamp) => "bandcamp",
        Some(ScopedProvider::Netease) => "netease",
        Some(ScopedProvider::Monochrome) => "monochrome",
        Some(ScopedProvider::Khinsider) => "khinsider",
        None => "deezer",
    }
}

#[cfg(test)]
mod tests;

pub(super) async fn exact_edition(
    catalog: &Catalog,
    album: &crate::metadata::deezer::DiscoveryAlbum,
) -> Option<crate::catalog::artist_evidence::Release> {
    let cache = artist_groups::proof::RequestCache::for_release_cards();
    cache
        .observed_release(catalog, album.artist.as_ref()?, &album.id)
        .await
}
