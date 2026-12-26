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
    find_seeded(catalog, name, &[]).await
}

async fn find_seeded(
    catalog: &Catalog,
    name: &str,
    seeds: &[DiscoveryArtist],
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
    // An explicit artist page supplies an exact anchor, even when a catalog's
    // name search omits its own current profile. No disabled source is added.
    let mut seen: std::collections::HashSet<_> = result
        .artists
        .iter()
        .map(|artist| artist.id.clone())
        .collect();
    for seed in seeds {
        if crate::catalog::artist_identity_groups::artist_source(&seed.id)
            .is_some_and(|source| sources.contains(&source))
            && seen.insert(seed.id.clone())
        {
            result.artists.push(seed.clone());
        }
    }
    let raw = result.artists.clone();
    let identified = Box::pin(artist_groups::identify(
        catalog,
        &mut result,
        &sources,
        Some(name),
    ))
    .await;
    result.partial |= identified.is_err();
    // Identity proof already finished; only the returned display name changes.
    let presentation = artist_groups::display_names::apply(&catalog.database, &mut result).await;
    result.partial |= presentation.is_err();
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for artist in raw {
        let root = result
            .canonical_artists
            .get(&artist.id)
            .unwrap_or(&artist.id);
        if seen.insert(root.clone()) {
            let name = result
                .artists
                .iter()
                .find(|candidate| {
                    result
                        .canonical_artists
                        .get(&candidate.id)
                        .unwrap_or(&candidate.id)
                        == root
                })
                .map_or_else(|| artist.name.clone(), |candidate| candidate.name.clone());
            found.push(DiscoveryArtist {
                id: root.clone(),
                name,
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

/// The same name discovery and exhaustive album review used by import, but
/// scoped to an exact artist page and never to an import preview or its cache.
pub(in crate::catalog::metadata_api) async fn force(
    catalog: &Catalog,
    requested: &str,
) -> Result<serde_json::Value, AuthFailure> {
    use crate::catalog::artist_identity_groups as groups;
    use crate::metadata::single_flight::SingleFlight;
    use std::sync::LazyLock;
    static FLIGHT: LazyLock<SingleFlight> = LazyLock::new(SingleFlight::default);

    let (name, keys) =
        if let Some((profile, keys)) = group_page::related_ids(catalog, requested).await? {
            // Dedup evidence still uses the original source spelling, not a
            // presentation alias selected from the confirmed group.
            let name: String = sqlx::query_scalar("SELECT name FROM artists WHERE id=?")
                .bind(&profile.id)
                .fetch_one(&catalog.database)
                .await?;
            (name, keys)
        } else {
            let source = groups::artist_source(requested).ok_or(AuthFailure::ArtistNotFound)?;
            if !super::super::import_lookup::plan(catalog)
                .await?
                .contains(&source)
            {
                return Err(AuthFailure::Forbidden);
            }
            let artist = if source == SourceId::Deezer {
                catalog
                    .discovery
                    .as_ref()
                    .ok_or(AuthFailure::Unavailable)?
                    .artist_identity(requested)
                    .await
                    .map_err(failure)?
            } else {
                scoped_page(catalog, Scope::Artist, requested)
                    .await
                    .map_err(failure)?
                    .artists
                    .into_iter()
                    .find(|artist| artist.id == requested)
                    .ok_or(AuthFailure::ArtistNotFound)?
            };
            if artist.id != requested {
                return Err(AuthFailure::ArtistNotFound);
            }
            (artist.name, vec![artist.id])
        };
    if name.trim().is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
        return Err(AuthFailure::Validation);
    }
    let enabled = super::super::import_lookup::plan(catalog).await?;
    if !keys
        .iter()
        .any(|key| groups::artist_source(key).is_some_and(|source| enabled.contains(&source)))
    {
        return Err(AuthFailure::Forbidden);
    }
    let _guard = FLIGHT
        .try_enter(&name_key(&name))
        .ok_or(AuthFailure::RateLimited(12))?;
    let seeds: Vec<_> = keys
        .iter()
        .map(|id| DiscoveryArtist {
            id: id.clone(),
            name: name.clone(),
            artwork: None,
            release_count: None,
        })
        .collect();
    crate::ai::cache::fresh(async {
        let (_, partial) = Box::pin(find_seeded(catalog, &name, &seeds)).await.map_err(failure)?;
        let (root, members) = if let Some((profile, members)) = group_page::related_ids(catalog, requested).await? {
            (profile.id, members.len())
        } else {
            (requested.to_owned(), 1)
        };
        let page = Box::pin(super::artist_page_cache::force_import_page(catalog, &root)).await.map_err(failure)?;
        Ok(serde_json::json!({"artist_id":root,"partial":partial || page.partial || page.artists.is_empty(),"artist_profiles":members,"releases":page.albums.len(),"release_aliases":page.release_card_aliases.len()}))
    }).await
}
