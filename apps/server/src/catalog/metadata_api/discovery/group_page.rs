use std::collections::{BTreeMap, HashSet};

use super::{super::release_decisions as saved, *};
use crate::catalog::{artist_identity, artist_identity_groups as groups};
use meowwave_native_music::provider_registry::central::SourceOperation;

pub(super) mod release_cards;
mod snapshots;

pub(super) async fn related_ids(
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
    page_with_verification_budget(catalog, id, Duration::from_secs(10)).await
}

pub(super) async fn page_for_import(
    catalog: &Catalog,
    id: &str,
    previous: Option<&BTreeMap<String, String>>,
) -> Result<Option<DiscoveryResult>, MetadataError> {
    page_with_mode(catalog, id, Duration::from_secs(60), true, previous).await
}

async fn page_with_verification_budget(
    catalog: &Catalog,
    id: &str,
    verification_budget: Duration,
) -> Result<Option<DiscoveryResult>, MetadataError> {
    page_with_mode(catalog, id, verification_budget, false, None).await
}

async fn page_with_mode(
    catalog: &Catalog,
    id: &str,
    verification_budget: Duration,
    exhaustive: bool,
    previous: Option<&BTreeMap<String, String>>,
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
    let (original, decisions) = load_decisions(catalog, &profile.id).await?;
    let editions = edition_groups(original.clone());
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
            let (page, failed) = snapshots::read(catalog, source, key, !disabled, exhaustive).await;
            Some((source, key, page, failed))
        }
    };
    let source_count = if exhaustive {
        sources.len()
    } else {
        sources.len().min(6)
    };
    let pages = super::artist_groups::proof::collect((0..source_count).map(load)).await;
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
    // Fingerprint raw provider cards before aliases choose a shared display title.
    // A complete, unchanged listing needs no repeated release-pair verification.
    if exhaustive {
        result.import_release_cards = releases
            .iter()
            .map(|(album, _)| (album.id.clone(), album.clone()))
            .collect();
    }
    let unchanged = previous.is_some_and(|previous| {
        !result.partial
            && releases
                .iter()
                .filter(|(_, primary)| {
                    sources
                        .iter()
                        .any(|(disabled, _, _, key)| !disabled && *key == primary)
                })
                .all(|(album, _)| previous.get(&album.id) == Some(&album.import_fingerprint()))
    });
    let contradicted = if unchanged {
        vec![]
    } else {
        release_cards::audit::contradicted(catalog, &releases, &sources, &decisions).await
    };
    let (original, decisions) =
        if saved::reject_auto_track_count(catalog, &profile.id, contradicted)
            .await
            .unwrap_or(false)
        {
            load_decisions(catalog, &profile.id).await?
        } else {
            (original, decisions)
        };
    let editions = edition_groups(original.clone());
    let (extra_pairs, verification_partial) = if unchanged {
        (vec![], false)
    } else {
        release_cards::verify_variants(
            catalog,
            &releases,
            &sources,
            &editions,
            &result.tracks,
            verification_budget,
            exhaustive,
        )
        .await
    };
    result.partial |= verification_partial;
    let (pairs, decisions) = if extra_pairs.is_empty() {
        (original, decisions)
    } else {
        let keys = releases
            .iter()
            .filter(|(album, primary)| release_cards::page_credit(album, primary, &result.tracks))
            .map(|(album, primary)| (album.id.as_str(), primary.as_str()))
            .collect();
        if let Err(error) = saved::save_verified(catalog, &profile.id, extra_pairs, &keys).await {
            result.partial |= exhaustive;
            if crate::metadata::debug_enabled() {
                eprintln!("Artist release identity: save skipped ({error:?})");
            }
        }
        load_decisions(catalog, &profile.id).await?
    };
    let card_editions = edition_groups(pairs);
    if crate::metadata::debug_enabled() {
        eprintln!(
            "Artist discography: profiles={} input_albums={} verified_release_ids={}",
            keys.len(),
            releases.len(),
            card_editions.len()
        );
    }
    let mut vetoes = Vec::new();
    let mut titles = BTreeMap::new();
    for entry in decisions {
        if !entry.active {
            vetoes.push(entry.pair());
        } else if let (Some(component), Some(chosen), Some(title)) = (
            card_editions.get(&entry.first_release_id),
            entry.retained_title_release_id,
            entry.retained_title,
        ) {
            if card_editions.get(&entry.second_release_id) != Some(component) {
                continue;
            }
            titles.insert(component.clone(), title);
            result
                .manual_release_merges
                .push(crate::metadata::deezer::ManualReleaseMerge {
                    release_ids: [entry.first_release_id, entry.second_release_id],
                    retained_title_release_id: chosen,
                    revision: entry.revision,
                });
        }
    }
    for (album, primary) in &releases {
        let enabled_primary = sources.iter().any(|(disabled, _, source, key)| {
            !disabled && *key == primary && saved::album_source(&album.id) == Some(*source)
        });
        if enabled_primary
            && album
                .artist
                .as_ref()
                .is_some_and(|artist| artist.id == *primary)
        {
            result
                .manual_release_merge_ids
                .insert(album.id.clone(), album.id.clone());
        }
    }
    (result.albums, result.release_card_aliases) =
        release_cards::cards_with_choices(releases, &card_editions, &titles, &vetoes);
    if crate::metadata::debug_enabled() {
        eprintln!(
            "Artist discography: output_albums={} release_aliases={}",
            result.albums.len(),
            result.release_card_aliases.len()
        );
    }
    let public_ids: HashSet<_> = result
        .albums
        .iter()
        .map(|album| album.id.as_str())
        .chain(result.release_card_aliases.keys().map(String::as_str))
        .collect();
    result
        .manual_release_merge_ids
        .retain(|id, _| public_ids.contains(id.as_str()));
    result.manual_release_merges.retain(|entry| {
        entry
            .release_ids
            .iter()
            .any(|id| public_ids.contains(id.as_str()))
    });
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

async fn load_decisions(
    catalog: &Catalog,
    artist: &str,
) -> Result<(Vec<saved::Pair>, Vec<saved::Decision>), MetadataError> {
    let mut tx = catalog.database.begin().await?;
    let legacy = saved::legacy(&mut tx, artist)
        .await
        .map_err(|_| MetadataError::Unavailable)?;
    let decisions = saved::decisions(&mut tx, artist)
        .await
        .map_err(|_| MetadataError::Unavailable)?;
    tx.commit().await?;
    Ok((saved::projection(legacy, &decisions), decisions))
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
