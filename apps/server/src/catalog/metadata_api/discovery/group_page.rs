use std::collections::{BTreeMap, HashSet};

use super::*;
use crate::catalog::{artist_identity, artist_identity_groups as groups};
use meowwave_native_music::provider_registry::central::SourceOperation;

mod release_cards;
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
    // One exact provider link is already enough to route a provider page and
    // a saved artist to the same UUID. Multiple providers need extra proof.
    Ok((!keys.is_empty()).then_some((profile, keys)))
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
    let editions = edition_groups(pairs.clone());
    let mut sources: Vec<_> = keys
        .iter()
        .filter_map(|key| groups::artist_source(key).map(|source| (source, key)))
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
    let mut releases = Vec::new();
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
    let pages = super::artist_groups::proof::collect((0..sources.len().min(6)).map(load)).await;
    for (source, key, page, failed) in pages.into_iter().flatten() {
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
            if !current_art {
                album.artwork = None;
                if let Some(artist) = &mut album.artist {
                    artist.artwork = None;
                }
            }
            releases.push((album, key.clone()));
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
            if let Some(album) = &track.album {
                let other_album_artist = album
                    .artist
                    .as_ref()
                    .is_some_and(|artist| !keys.contains(&artist.id));
                let visible_credit = std::iter::once(&track.artist)
                    .chain(track.contributors.iter().flatten())
                    .any(|artist| keys.contains(&artist.id));
                if other_album_artist
                    && visible_credit
                    && !releases.iter().any(|(known, _)| known.id == album.id)
                {
                    releases.push((album.clone(), key.clone()));
                }
            }
            result.tracks.push(track);
        }
    }
    let extra_pairs = release_cards::verify_variants(catalog, &releases, &sources, &editions).await;
    let card_editions = if extra_pairs.is_empty() {
        editions
    } else {
        edition_groups(pairs.into_iter().chain(extra_pairs).collect())
    };
    (result.albums, result.release_card_aliases) = release_cards::cards(releases, &card_editions);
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
