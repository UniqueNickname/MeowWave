use std::collections::{BTreeMap, HashSet};

use meowwave_native_music::provider_registry::central::{SourceId, SourceOperation};
use tokio::time::{timeout_at, Instant};

use super::*;
use crate::{
    catalog::{artist_evidence, artist_identity_groups as groups, search_key},
    metadata::deezer::{DiscoveryAlbum, DiscoveryArtist},
};

pub(super) mod display_names;
pub(super) mod proof;
mod reconcile;
mod recording_evidence;
mod renamed;

const PROOF_BUDGET: Duration = Duration::from_secs(18);
const RELEASE_LIMIT: usize = 6;
const ALIAS_RELEASE_LIMIT: usize = 8;

const SEARCH_PROFILES: usize = 120;
const COHORT_LIMIT: usize = 2;
const PROFILES_PER_COHORT: usize = 12;
const PAIRS_PER_COHORT: usize = PROFILES_PER_COHORT * (PROFILES_PER_COHORT - 1) / 2;

type Aliases = BTreeMap<String, Vec<String>>;

struct Cohort<'a> {
    key: String,
    profiles: Vec<&'a DiscoveryArtist>,
}

fn lookup_labels<'a>(
    artist: &'a DiscoveryArtist,
    aliases: &'a Aliases,
) -> impl Iterator<Item = &'a str> {
    std::iter::once(artist.name.as_str()).chain(
        aliases
            .get(&artist.id)
            .into_iter()
            .flatten()
            .map(String::as_str),
    )
}

// A secondary lookup key, never identity evidence. Preserve non-Latin
// combining marks (e.g. Japanese voiced kana) and only fold Latin accents.
pub(super) fn candidate_key(name: &str) -> String {
    use icu_normalizer::DecomposingNormalizer;
    use icu_properties::{
        props::{GeneralCategory, GeneralCategoryGroup},
        CodePointMapData,
    };
    let key = search_key(name).replace(['‐', '‑', '–', '—'], "-");
    let normalized = DecomposingNormalizer::new_nfd().normalize(&key);
    let categories = CodePointMapData::<GeneralCategory>::new();
    let mut ascii_letter = false;
    normalized
        .chars()
        .filter(|ch| {
            if GeneralCategoryGroup::Mark.contains(categories.get(*ch)) {
                return !ascii_letter;
            }
            ascii_letter = ch.is_ascii_alphabetic();
            true
        })
        .collect()
}

fn cohorts<'a>(
    artists: &'a [DiscoveryArtist],
    enabled: &[SourceId],
    aliases: &Aliases,
) -> Vec<Cohort<'a>> {
    let mut names: BTreeMap<String, Vec<&DiscoveryArtist>> = BTreeMap::new();
    let mut order = Vec::new();
    for artist in artists {
        if !groups::artist_source(&artist.id).is_some_and(|source| enabled.contains(&source)) {
            continue;
        }
        for key in lookup_labels(artist, aliases)
            .map(candidate_key)
            .filter(|key| !key.is_empty())
        {
            let entry = names.entry(key.clone()).or_insert_with(|| {
                order.push(key);
                Vec::new()
            });
            if !entry.iter().any(|other| other.id == artist.id) {
                entry.push(artist);
            }
        }
    }
    order
        .into_iter()
        .filter_map(|key| {
            let profiles = names.remove(&key)?;
            let sources: std::collections::BTreeSet<_> = profiles
                .iter()
                .filter_map(|artist| groups::artist_source(&artist.id))
                .collect();
            (profiles.len() <= PROFILES_PER_COHORT && sources.len() >= 2)
                .then_some(Cohort { key, profiles })
        })
        .collect()
}

fn planned_cohorts<'a>(
    artists: &'a [DiscoveryArtist],
    enabled: &[SourceId],
    query: Option<&str>,
    aliases: &Aliases,
) -> Vec<Cohort<'a>> {
    let mut planned = cohorts(artists, enabled, aliases);
    // Reserve the budget for the exact term before fuzzy result groups.
    if let Some(term) = query.map(candidate_key) {
        if planned.iter().any(|cohort| cohort.key == term) {
            planned.retain(|cohort| cohort.key == term);
        } else {
            // A result with the exact localized name can advertise another
            // spelling already present in this response. Do not infer aliases
            // from unrelated partial matches or issue extra searches.
            planned.sort_by_key(|cohort| {
                !cohort
                    .profiles
                    .iter()
                    .any(|artist| candidate_key(&artist.name) == term)
            });
        }
    }
    planned.truncate(COHORT_LIMIT);
    planned
}

fn candidates<'a>(
    a: &'a [DiscoveryAlbum],
    b: &'a [DiscoveryAlbum],
    limit: usize,
) -> Vec<(&'a str, &'a str)> {
    let label = |album: &DiscoveryAlbum| artist_evidence::release_label(&album.title);
    let mut titles = HashSet::new();
    let mut matches: Vec<_> = a
        .iter()
        .filter_map(|left| {
            let key = label(left);
            if key.is_empty() || !titles.insert(key.clone()) {
                return None;
            }
            let l: Vec<_> = a.iter().filter(|album| label(album) == key).collect();
            let r: Vec<_> = b.iter().filter(|album| label(album) == key).collect();
            match (l.as_slice(), r.as_slice()) {
                ([left], [right]) => Some((*left, *right)),
                _ => dated_candidate(&l, &r),
            }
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
        let date_delta = album_day_distance(left, right);
        let full = left.release_type == right.release_type
            && matches!(left.release_type.as_deref(), Some("album" | "ep"));
        (
            // Give two independent full albums a chance even when one
            // provider publishes the previous/next day. This only plans
            // requests; the detailed edition proof still checks date,
            // positions, recording versions, lengths and credits.
            if date_delta.is_some_and(|days| days <= 1) {
                if full {
                    0
                } else if artist_evidence::strength::album_format_disagrees(
                    left.release_type.as_deref(),
                    right.release_type.as_deref(),
                ) {
                    1
                } else {
                    2
                }
            } else {
                2
            },
            date_delta != Some(0),
            label(left) == label(right)
                && ["deluxe", "remix", "instrumental", "anniversary"]
                    .iter()
                    .any(|variant| title.contains(variant)),
            left.release_type.as_deref() == Some("single"),
        )
    });
    matches
        .into_iter()
        .take(limit)
        .map(|(left, right)| (left.id.as_str(), right.id.as_str()))
        .collect()
}

fn album_day_distance(left: &DiscoveryAlbum, right: &DiscoveryAlbum) -> Option<i64> {
    let day = |album: &DiscoveryAlbum| {
        time::Date::parse(
            album.release_date.as_deref()?,
            &time::format_description::well_known::Iso8601::DATE,
        )
        .ok()
    };
    Some((day(left)? - day(right)?).whole_days().abs())
}

// Storefronts may list an EP and an earlier single under the same title.
// Use only a unique full-day match and never resolve same-day ambiguity
// by list position. The detailed release/recording proof is still mandatory.
fn album_days_match(left: &DiscoveryAlbum, right: &DiscoveryAlbum) -> bool {
    album_day_distance(left, right) == Some(0)
}

fn dated_candidate<'a>(
    a: &[&'a DiscoveryAlbum],
    b: &[&'a DiscoveryAlbum],
) -> Option<(&'a DiscoveryAlbum, &'a DiscoveryAlbum)> {
    let mut pairs = a.iter().copied().filter_map(|left| {
        let mut other = b
            .iter()
            .copied()
            .filter(|right| album_days_match(left, right));
        let right = other.next()?;
        (other.next().is_none() && a.iter().filter(|x| album_days_match(x, right)).count() == 1)
            .then_some((left, right))
    });
    let first = pairs.next()?;
    let Some(second) = pairs.next() else {
        return Some(first);
    };
    let collection =
        |release: &DiscoveryAlbum| matches!(release.release_type.as_deref(), Some("album" | "ep"));
    let mut full = std::iter::once(first)
        .chain(std::iter::once(second))
        .chain(pairs)
        .filter(|(left, right)| collection(left) && collection(right));
    let only = full.next()?;
    full.next().is_none().then_some(only)
}

async fn local_candidates(
    catalog: &Catalog,
    live: &[DiscoveryArtist],
    aliases: &Aliases,
) -> Result<Vec<DiscoveryArtist>, AuthFailure> {
    let names: HashSet<_> = live
        .iter()
        .take(60)
        .filter(|item| groups::artist_source(&item.id).is_some())
        .flat_map(|item| {
            lookup_labels(item, aliases).flat_map(|label| [search_key(label), candidate_key(label)])
        })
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
        return attach_credit_routes(catalog, result).await;
    }
    let local = if enabled.len() >= 2 && result.artists.len() <= SEARCH_PROFILES {
        local_candidates(catalog, &result.artists, &result.artist_lookup_aliases)
            .await
            .ok()
    } else {
        None
    };
    if let Some(local) = local {
        let mut candidates = result.artists.clone();
        candidates.extend(local);
        let listed: HashSet<_> = result.artists.iter().map(|item| item.id.as_str()).collect();
        let deadline = Instant::now() + PROOF_BUDGET;
        for cohort in planned_cohorts(&candidates, enabled, query, &result.artist_lookup_aliases) {
            if let Err(error) = reconcile::compare_cohort(
                catalog,
                cohort,
                &listed,
                enabled,
                deadline,
                &result.artist_lookup_aliases,
                result,
            )
            .await
            {
                if crate::metadata::debug_enabled() {
                    eprintln!("Artist identity: local check failed ({error:?})");
                }
            }
        }
    }

    if let Err(error) = Box::pin(renamed::reconcile(catalog, result, enabled, query)).await {
        if crate::metadata::debug_enabled() {
            eprintln!("Artist identity: provider rename check failed ({error:?})");
        }
    }
    attach_credit_routes(catalog, result).await?;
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

pub(super) async fn attach_credit_routes(
    catalog: &Catalog,
    result: &mut DiscoveryResult,
) -> Result<(), AuthFailure> {
    let credits = result
        .artists
        .iter()
        .chain(result.tracks.iter().flat_map(|track| {
            std::iter::once(&track.artist).chain(track.contributors.iter().flatten())
        }))
        .chain(
            result
                .albums
                .iter()
                .chain(
                    result
                        .tracks
                        .iter()
                        .filter_map(|track| track.album.as_ref()),
                )
                .filter_map(|album| album.artist.as_ref()),
        );
    let mut seen = HashSet::new();
    let keys: Vec<_> = credits
        .map(|artist| artist.id.as_str())
        .filter(|id| groups::artist_source(id).is_some() && seen.insert(*id))
        .take(120)
        .collect();
    if !keys.is_empty() {
        let mut db = catalog.database.acquire().await?;
        result
            .canonical_artists
            .extend(groups::resolve_keys(&mut db, &keys).await?);
    }
    let track_ids: Vec<_> = result
        .tracks
        .iter()
        .take(120)
        .map(|track| track.id.as_str())
        .collect();
    if !track_ids.is_empty() {
        if let [artist] = result.artists.as_slice() {
            if Uuid::parse_str(&artist.id).is_ok() {
                let _ = Box::pin(renamed::backfill(catalog, &artist.id)).await;
            }
        }
        let mut db = catalog.database.acquire().await?;
        result.verified_recording_aliases =
            groups::recording_pairs::read(&mut db, &track_ids).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
