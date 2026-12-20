use std::collections::{BTreeMap, HashSet};

use super::*;
use crate::catalog::{artist_identity, artist_identity_groups as groups};
use meowwave_native_music::provider_registry::central::SourceOperation;

mod snapshots;

async fn related_ids(
    catalog: &Catalog,
    id: &str,
) -> Result<Option<(artist_identity::ArtistIdentity, Vec<String>)>, AuthFailure> {
    let mut db = catalog.database.acquire().await?;
    let profile = if Uuid::parse_str(id).is_ok() {
        match artist_identity::get(&mut db, id).await {
            Ok(profile) => profile,
            Err(AuthFailure::ArtistNotFound) => return Ok(None),
            Err(error) => return Err(error),
        }
    } else if let Some(profile) = artist_identity::by_discovery(&mut db, id).await? {
        profile
    } else {
        return Ok(None);
    };
    let keys = groups::keys_for(&mut db, &profile.id).await?;
    Ok((keys.len() > 1).then_some((profile, keys)))
}

fn artist_source(id: &str) -> Option<SourceId> {
    match DiscoveryEntity::Artist.scoped(id) {
        Some(ScopedProvider::Bandcamp) => Some(SourceId::Bandcamp),
        Some(ScopedProvider::Netease) => Some(SourceId::Netease),
        Some(ScopedProvider::Monochrome) => Some(SourceId::Monochrome),
        Some(ScopedProvider::Khinsider) => None,
        None => DiscoveryEntity::Artist
            .valid(id)
            .then_some(SourceId::Deezer),
    }
}

pub(super) async fn page(
    catalog: &Catalog,
    id: &str,
) -> Result<Option<DiscoveryResult>, MetadataError> {
    let Some((profile, keys)) = related_ids(catalog, id)
        .await
        .map_err(|_| MetadataError::Unavailable)?
    else {
        return Ok(None);
    };
    let Some(snapshot) = crate::source_policy::server_rules(&catalog.database).await else {
        return Err(MetadataError::Unavailable);
    };
    let pairs = sqlx::query_as::<_, (String, String)>(
        "SELECT e.first_provider_id,e.second_provider_id FROM artist_identity_release_equivalences e
         JOIN artist_identity_members m ON m.member_id=e.member_id WHERE m.canonical_id=?",
    )
    .bind(&profile.id)
    .fetch_all(&catalog.database)
    .await?;
    let editions = edition_groups(pairs);
    let mut sources: Vec<_> = keys
        .iter()
        .filter_map(|key| artist_source(key).map(|source| (source, key)))
        .filter_map(|(source, key)| {
            let rule = snapshot.rule(SourceOperation::Metadata, source)?;
            let enabled = snapshot.allows(SourceOperation::Metadata, source);
            Some((!enabled, rule.priority, source, key))
        })
        .collect();
    sources.sort_by_key(|(disabled, priority, _, _)| (*disabled, *priority));
    let mut result = DiscoveryResult {
        canonical_artists: keys
            .iter()
            .map(|key| (key.clone(), profile.id.clone()))
            .collect(),
        ..Default::default()
    };
    result
        .canonical_artists
        .insert(id.to_owned(), profile.id.clone());
    let mut observed_art = None;
    let mut releases = HashSet::new();
    let mut track_ids = HashSet::new();
    let mut tracks_meta: Vec<(String, String, u64, Vec<String>)> = Vec::new();
    let load = |index: usize| {
        let candidate = sources.get(index).copied();
        async move {
            let (disabled, _, source, key) = candidate?;
            let (page, failed) = snapshots::read(catalog, source, key, !disabled).await;
            Some((source, key, page, failed))
        }
    };
    let (a, b, c) = tokio::join!(load(0), load(1), load(2));
    for (source, key, page, failed) in [a, b, c].into_iter().flatten() {
        result.partial |= failed;
        let Some(page) = page else {
            continue;
        };
        result.partial |= page.partial;
        let art = match source {
            SourceId::Deezer => crate::metadata::source::DEEZER_ARTWORK,
            SourceId::Monochrome => crate::metadata::source::MONOCHROME_ARTWORK,
            SourceId::Bandcamp => crate::metadata::source::BANDCAMP_ARTWORK,
            SourceId::Netease => crate::metadata::source::NETEASE_ARTWORK,
            _ => continue,
        };
        let current_art = art.permitted(&catalog.database).await;
        if current_art && observed_art.is_none() {
            observed_art = page
                .artists
                .iter()
                .find(|artist| artist.id == *key)
                .and_then(|artist| artist.artwork.clone());
        }
        for mut album in page.albums {
            let identity = editions.get(&album.id).unwrap_or(&album.id);
            if releases.insert(identity.clone()) {
                if !current_art {
                    album.artwork = None;
                    if let Some(artist) = &mut album.artist {
                        artist.artwork = None;
                    }
                }
                result.albums.push(album);
            }
        }
        for mut track in page.tracks {
            if !track_ids.insert(track.id.clone()) {
                continue;
            }
            if let Some(album) = &mut track.album {
                let identity = editions.get(&album.id).unwrap_or(&album.id);
                let has_evidence = editions.contains_key(&album.id);
                if has_evidence {
                    let title = crate::catalog::search_key(&track.title);
                    let credits: Vec<_> = std::iter::once(&track.artist)
                        .chain(track.contributors.iter().flatten())
                        .map(|artist| crate::catalog::search_key(&artist.name))
                        .collect();
                    if tracks_meta
                        .iter()
                        .any(|(release, other_title, duration, other_credits)| {
                            release == identity
                                && other_title == &title
                                && duration.abs_diff(track.duration_ms) <= 2500
                                && other_credits == &credits
                        })
                    {
                        continue;
                    }
                    tracks_meta.push((identity.clone(), title, track.duration_ms, credits));
                }
            }
            if !current_art {
                track.artist.artwork = None;
                for credit in track.contributors.iter_mut().flatten() {
                    credit.artwork = None;
                }
                if let Some(album) = &mut track.album {
                    album.artwork = None;
                    if let Some(artist) = &mut album.artist {
                        artist.artwork = None;
                    }
                }
            }
            result.tracks.push(track);
        }
    }
    let name: Option<String> =
        sqlx::query_scalar("SELECT display_name FROM admin_artist_profiles WHERE artist_id=?")
            .bind(&profile.id)
            .fetch_optional(&catalog.database)
            .await?
            .flatten();
    result
        .artists
        .push(crate::metadata::deezer::DiscoveryArtist {
            id: profile.id,
            name: name.unwrap_or(profile.name),
            artwork: observed_art,
            release_count: (!result.partial).then_some(result.albums.len() as u64),
        });
    Ok(Some(result))
}

fn edition_groups(pairs: Vec<(String, String)>) -> BTreeMap<String, String> {
    let mut components: Vec<HashSet<String>> = Vec::new();
    for (a, b) in pairs {
        let mut current = HashSet::from([a, b]);
        let mut i = 0;
        while i < components.len() {
            if components[i].is_disjoint(&current) {
                i += 1;
            } else {
                current.extend(components.swap_remove(i));
            }
        }
        components.push(current);
    }
    let mut map = BTreeMap::new();
    for group in components {
        let namespaces: HashSet<_> = group
            .iter()
            .map(|id| DiscoveryEntity::Album.scoped(id))
            .map(|source| match source {
                Some(ScopedProvider::Bandcamp) => 1,
                Some(ScopedProvider::Monochrome) => 2,
                Some(ScopedProvider::Netease) => 3,
                Some(ScopedProvider::Khinsider) => 4,
                None => 0,
            })
            .collect();
        // Conflicting IDs in a namespace cannot describe a unique edition.
        if namespaces.len() == group.len() {
            if let Some(canonical) = group.iter().min().cloned() {
                map.extend(group.into_iter().map(|id| (id, canonical.clone())));
            }
        }
    }
    map
}
