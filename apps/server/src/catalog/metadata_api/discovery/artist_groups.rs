use std::collections::{BTreeMap, HashSet};

use meowwave_native_music::{
    discovery_id::Entity,
    provider_registry::central::{SourceId, SourceOperation},
};
use tokio::time::timeout;

use super::*;
use crate::{
    catalog::{artist_evidence, artist_identity_groups as groups, search_key},
    metadata::deezer::{DiscoveryAlbum, DiscoveryArtist},
};

mod proof;
mod third;

const PROOF_BUDGET: Duration = Duration::from_secs(7);
const RELEASE_LIMIT: usize = 4;

fn deezer(item: &DiscoveryArtist) -> bool {
    Entity::Artist.valid(&item.id) && Entity::Artist.scoped(&item.id).is_none()
}

fn mono(item: &DiscoveryArtist) -> bool {
    Entity::Artist.monochrome_number(&item.id).is_some()
}

fn netease(item: &DiscoveryArtist) -> bool {
    Entity::Artist.netease_number(&item.id).is_some()
}

fn pairs(artists: &[DiscoveryArtist]) -> Vec<(&DiscoveryArtist, &DiscoveryArtist)> {
    let mut names: BTreeMap<String, Vec<&DiscoveryArtist>> = BTreeMap::new();
    for artist in artists.iter().take(60) {
        let entry = names.entry(search_key(&artist.name)).or_default();
        if !entry.iter().any(|other| other.id == artist.id) {
            entry.push(artist);
        }
    }
    let mut used = HashSet::new();
    artists
        .iter()
        .filter_map(|artist| {
            let key = search_key(&artist.name);
            let entries = names.get(&key)?;
            if key.is_empty() || !matches!(entries.len(), 2 | 3) || !used.insert(key) {
                return None;
            }
            match entries.as_slice() {
                [a, b] if deezer(a) && mono(b) => Some((*a, *b)),
                [a, b] if deezer(b) && mono(a) => Some((*b, *a)),
                [_, _, _]
                    if entries
                        .iter()
                        .filter(|candidate| netease(candidate))
                        .count()
                        == 1 =>
                {
                    entries
                        .iter()
                        .copied()
                        .find(|x| deezer(x))
                        .zip(entries.iter().copied().find(|x| mono(x)))
                }
                _ => None,
            }
        })
        .take(2)
        .collect()
}

fn candidates<'a>(a: &'a [DiscoveryAlbum], b: &'a [DiscoveryAlbum]) -> Vec<(&'a str, &'a str)> {
    let label = |album: &DiscoveryAlbum| artist_evidence::release_label(&album.title);
    a.iter()
        .filter_map(|left| {
            let key = label(left);
            if key.is_empty() || a.iter().filter(|album| label(album) == key).count() != 1 {
                return None;
            }
            let mut found = b.iter().filter(|item| label(item) == key);
            let right = found.next()?;
            found
                .next()
                .is_none()
                .then_some((left.id.as_str(), right.id.as_str()))
        })
        .take(RELEASE_LIMIT)
        .collect()
}

async fn compare_pair(
    catalog: &Catalog,
    a: &DiscoveryArtist,
    b: &DiscoveryArtist,
) -> Result<(), AuthFailure> {
    // A queued request rechecks persisted decisions before opening the network.
    let _flight = catalog
        .artist_evidence_flight
        .enter(&format!("{}/{}", a.id, b.id))
        .await
        .map_err(|_| AuthFailure::Unavailable)?;
    {
        let mut db = catalog.database.acquire().await?;
        if !groups::eligible_pair(&mut db, &a.id, &b.id).await? {
            return Ok(());
        }
    }
    if let Some(proof) = proof::compare(catalog, a, b).await {
        let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
        let policy = crate::source_policy::in_transaction(&mut tx).await?;
        if [SourceId::Deezer, SourceId::Monochrome]
            .into_iter()
            .all(|id| policy.allows(SourceOperation::Metadata, id))
        {
            groups::confirm(&mut tx, a.clone(), b.clone(), proof.method, &proof.editions).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

async fn local_candidates(
    catalog: &Catalog,
    live: &[DiscoveryArtist],
) -> Result<Vec<DiscoveryArtist>, AuthFailure> {
    let names: HashSet<_> = live
        .iter()
        .take(60)
        .filter(|item| deezer(item) || mono(item))
        .map(|item| search_key(&item.name))
        .collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut rows = sqlx::query_as::<_, (String, String)>(
        "WITH terms AS (SELECT value FROM json_each(?)),
         matches(label,artist_id) AS (
           SELECT a.sort_key,a.id FROM terms t JOIN artists a ON a.sort_key=t.value
           UNION SELECT n.search_key,n.entity_id FROM terms t JOIN names n ON n.search_key=t.value
                 WHERE n.kind='artist' AND n.name_kind IN ('alias','canonical')
         )
         SELECT d.discovery_id,m.label FROM matches m
         JOIN discovery_artist_identities d ON d.artist_id=m.artist_id
         ORDER BY m.label,d.discovery_id LIMIT 61",
    )
    .bind(serde_json::json!(names).to_string())
    .fetch_all(&catalog.database)
    .await?;
    if rows.len() > 60 {
        // A busy name must not become unambiguous by truncation.
        return Ok(Vec::new());
    }
    let existing: HashSet<_> = live.iter().map(|artist| artist.id.as_str()).collect();
    rows.retain(|(id, _)| !existing.contains(id.as_str()));
    Ok(rows
        .into_iter()
        .map(|(id, name)| DiscoveryArtist {
            id,
            name,
            artwork: None,
            release_count: None,
        })
        .collect())
}

pub(super) async fn identify(
    catalog: &Catalog,
    result: &mut DiscoveryResult,
    check_new: bool,
) -> Result<(), AuthFailure> {
    if result.artists.is_empty() {
        return Ok(());
    }
    if check_new {
        let mut candidates = result.artists.clone();
        candidates.extend(
            local_candidates(catalog, &result.artists)
                .await
                .unwrap_or_default(),
        );
        let listed: HashSet<_> = result.artists.iter().map(|item| item.id.as_str()).collect();
        let work = async {
            for (a, b) in pairs(&candidates) {
                if !listed.contains(a.id.as_str()) && !listed.contains(b.id.as_str()) {
                    continue;
                }
                compare_pair(catalog, a, b).await?;
                let key = search_key(&a.name);
                let mut additions = candidates
                    .iter()
                    .filter(|item| netease(item) && search_key(&item.name) == key);
                if let (Some(new), None) = (additions.next(), additions.next()) {
                    third::extend(catalog, new, a).await?;
                }
            }
            Ok::<_, AuthFailure>(())
        };
        // Metadata search remains usable even if proof fetch or DB writes fail.
        let _ = timeout(PROOF_BUDGET, work).await;
    }

    let keys: Vec<_> = result
        .artists
        .iter()
        .take(120)
        .map(|artist| artist.id.as_str())
        .collect();
    let mut db = catalog.database.acquire().await?;
    result.canonical_artists = groups::resolve_keys(&mut db, &keys).await?;
    let mut seen = HashSet::new();
    result.artists.retain(|artist| {
        seen.insert(
            result
                .canonical_artists
                .get(&artist.id)
                .cloned()
                .unwrap_or_else(|| artist.id.clone()),
        )
    });
    Ok(())
}

#[cfg(test)]
mod tests;
