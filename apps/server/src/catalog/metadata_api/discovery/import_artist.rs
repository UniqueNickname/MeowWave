//! Import uses the ordinary discovery identity pipeline and exhaustive release review.
use super::*;
use crate::metadata::deezer::DiscoveryArtist;

pub(in crate::catalog::metadata_api) fn name_key(value: &str) -> String {
    artist_groups::candidate_key(value)
}

async fn source_profiles(catalog: &Catalog, source: SourceId, name: &str) -> DiscoveryResult {
    let mut result = DiscoveryResult::default();
    let mut offset = 0;
    let mut seen_offsets = std::collections::HashSet::new();
    loop {
        if !seen_offsets.insert(offset) || offset > 500 {
            result.partial = true;
            break;
        }
        let query = DiscoveryQuery {
            scope: Scope::Artist,
            q: Some(name.to_owned()),
            id: None,
            offset,
        };
        let page = if source == SourceId::Deezer {
            match &catalog.discovery {
                Some(provider) => provider.import_artist_candidates(name, offset).await,
                None => Err(MetadataError::Unavailable),
            }
        } else {
            search_source(catalog, source, query).await
        };
        let page = match page {
            Ok(page) => page,
            Err(_) => {
                result.partial = true;
                break;
            }
        };
        let next = page.next_offset;
        let limited = source == SourceId::Monochrome && page.artists.len() >= 12;
        result = merge(Some(Ok(result)), Some(Ok(page))).unwrap_or_default();
        result.partial |= limited;
        let Some(next) = next else { break };
        offset = next;
    }
    result
}

pub(in crate::catalog::metadata_api) async fn find(
    catalog: &Catalog,
    name: &str,
) -> Result<(Vec<DiscoveryArtist>, bool), MetadataError> {
    let order = super::super::import_lookup::plan(catalog)
        .await
        .map_err(|_| MetadataError::Unavailable)?;
    let sources: Vec<_> = order
        .iter()
        .copied()
        .filter(|source| {
            matches!(
                source,
                SourceId::Deezer | SourceId::Monochrome | SourceId::Netease | SourceId::Bandcamp
            )
        })
        .collect();
    let pages = artist_groups::proof::collect(
        sources
            .iter()
            .map(|&source| source_profiles(catalog, source, name)),
    )
    .await;
    let mut result = DiscoveryResult::default();
    for page in pages {
        result = merge(Some(Ok(result)), Some(Ok(page)))?;
    }
    let wanted = name_key(name);
    let mut seen = std::collections::HashSet::new();
    result.artists.retain(|artist| {
        seen.insert(artist.id.clone())
            && (name_key(&artist.name) == wanted
                || result
                    .artist_lookup_aliases
                    .get(&artist.id)
                    .is_some_and(|names| names.iter().any(|n| name_key(n) == wanted)))
    });
    let raw = result.artists.clone();
    let _ = Box::pin(artist_groups::identify(
        catalog,
        &mut result,
        &sources,
        Some(name),
    ))
    .await;
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for artist in raw {
        let root = result
            .canonical_artists
            .get(&artist.id)
            .unwrap_or(&artist.id);
        if seen.insert(root.clone()) {
            found.push(DiscoveryArtist {
                id: root.clone(),
                ..artist
            });
        }
    }
    Ok((found, result.partial))
}

pub(in crate::catalog::metadata_api) async fn page(
    catalog: &Catalog,
    id: &str,
    previous: Option<&std::collections::BTreeMap<String, String>>,
) -> Result<DiscoveryResult, MetadataError> {
    if let Some(page) = Box::pin(group_page::page_for_import(catalog, id, previous)).await? {
        return Ok(page);
    }
    if let Some(provider) = &catalog.netease {
        if id.starts_with("ne-b-") {
            return provider.import_artist_page(id).await;
        }
    }
    if let Some(provider) = &catalog.monochrome {
        if id.starts_with("mc-b-") {
            return provider.import_artist_page(id).await;
        }
    }
    Box::pin(resolve(
        catalog,
        DiscoveryQuery {
            scope: Scope::Artist,
            q: None,
            id: Some(id.to_owned()),
            offset: 0,
        },
    ))
    .await
}
