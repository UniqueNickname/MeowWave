use std::collections::{BTreeMap, HashSet};

use meowwave_native_music::provider_registry::central::{SourceId, SourceOperation};
use tokio::time::{timeout_at, Instant};

use super::*;
use crate::{
    catalog::{artist_evidence, artist_identity_groups as groups, search_key},
    metadata::deezer::{DiscoveryAlbum, DiscoveryArtist},
};

pub(super) mod proof;
mod reconcile;

const PROOF_BUDGET: Duration = Duration::from_secs(18);
const RELEASE_LIMIT: usize = 4;

const SEARCH_PROFILES: usize = 120;
const COHORT_LIMIT: usize = 2;
const PROFILES_PER_COHORT: usize = 12;
const PAIRS_PER_COHORT: usize = PROFILES_PER_COHORT * (PROFILES_PER_COHORT - 1) / 2;

struct Cohort<'a> {
    key: String,
    profiles: Vec<&'a DiscoveryArtist>,
}

fn cohorts<'a>(artists: &'a [DiscoveryArtist], enabled: &[SourceId]) -> Vec<Cohort<'a>> {
    let mut names: BTreeMap<String, Vec<&DiscoveryArtist>> = BTreeMap::new();
    for artist in artists {
        if !groups::artist_source(&artist.id).is_some_and(|source| enabled.contains(&source)) {
            continue;
        }
        let entry = names.entry(search_key(&artist.name)).or_default();
        if !entry.iter().any(|other| other.id == artist.id) {
            entry.push(artist);
        }
    }
    artists
        .iter()
        .filter_map(|artist| {
            let key = search_key(&artist.name);
            let profiles = names.remove(&key)?;
            let sources: std::collections::BTreeSet<_> = profiles
                .iter()
                .filter_map(|artist| groups::artist_source(&artist.id))
                .collect();
            (!key.is_empty() && profiles.len() <= PROFILES_PER_COHORT && sources.len() >= 2)
                .then_some(Cohort { key, profiles })
        })
        .collect()
}

fn planned_cohorts<'a>(
    artists: &'a [DiscoveryArtist],
    enabled: &[SourceId],
    query: Option<&str>,
) -> Vec<Cohort<'a>> {
    let mut planned = cohorts(artists, enabled);
    // An exact-name cohort may appear after several fuzzy matches, especially
    // with short queries. Reserve the request budget for the actual term first.
    if let Some(term) = query.map(search_key) {
        if planned.iter().any(|cohort| cohort.key == term) {
            planned.retain(|cohort| cohort.key == term);
        }
    }
    planned.truncate(COHORT_LIMIT);
    planned
}

fn candidates<'a>(a: &'a [DiscoveryAlbum], b: &'a [DiscoveryAlbum]) -> Vec<(&'a str, &'a str)> {
    let label = |album: &DiscoveryAlbum| artist_evidence::release_label(&album.title);
    let mut matches: Vec<_> = a
        .iter()
        .filter_map(|left| {
            let key = label(left);
            if key.is_empty() || a.iter().filter(|album| label(album) == key).count() != 1 {
                return None;
            }
            let mut found = b.iter().filter(|item| label(item) == key);
            let right = found.next()?;
            found.next().is_none().then_some((left, right))
        })
        .collect();
    let family = |album: &DiscoveryAlbum| artist_evidence::family_label(&album.title);
    let exact_left: HashSet<_> = matches.iter().map(|(left, _)| left.id.as_str()).collect();
    let exact_right: HashSet<_> = matches.iter().map(|(_, right)| right.id.as_str()).collect();
    matches.extend(a.iter().filter_map(|left| {
        let key = family(left);
        if key.is_empty()
            || exact_left.contains(left.id.as_str())
            || a.iter().filter(|album| family(album) == key).count() != 1
        {
            return None;
        }
        let mut options = b.iter().filter(|album| family(album) == key);
        let right = options.next()?;
        (options.next().is_none()
            && !exact_right.contains(right.id.as_str())
            && label(left) != label(right))
        .then_some((left, right))
    }));
    matches.sort_by_key(|(left, right)| {
        let title = artist_evidence::release_label(&left.title);
        (
            label(left) == label(right)
                && ["deluxe", "remix", "instrumental", "anniversary"]
                    .iter()
                    .any(|variant| title.contains(variant)),
            left.release_type.as_deref() == Some("single"),
        )
    });
    matches
        .into_iter()
        .take(RELEASE_LIMIT)
        .map(|(left, right)| (left.id.as_str(), right.id.as_str()))
        .collect()
}

async fn local_candidates(
    catalog: &Catalog,
    live: &[DiscoveryArtist],
) -> Result<Vec<DiscoveryArtist>, AuthFailure> {
    let names: HashSet<_> = live
        .iter()
        .take(60)
        .filter(|item| groups::artist_source(&item.id).is_some())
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
        return Err(AuthFailure::Unavailable);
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
    enabled: &[SourceId],
    query: Option<&str>,
) -> Result<(), AuthFailure> {
    if result.artists.is_empty() {
        return Ok(());
    }
    let local = if enabled.len() >= 2 && result.artists.len() <= SEARCH_PROFILES {
        local_candidates(catalog, &result.artists).await.ok()
    } else {
        None
    };
    if let Some(local) = local {
        let mut candidates = result.artists.clone();
        candidates.extend(local);
        let listed: HashSet<_> = result.artists.iter().map(|item| item.id.as_str()).collect();
        let deadline = Instant::now() + PROOF_BUDGET;
        for cohort in planned_cohorts(&candidates, enabled, query) {
            if let Err(error) =
                reconcile::compare_cohort(catalog, cohort, &listed, enabled, deadline).await
            {
                if crate::metadata::debug_enabled() {
                    eprintln!("Artist identity: local check failed ({error:?})");
                }
            }
        }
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
