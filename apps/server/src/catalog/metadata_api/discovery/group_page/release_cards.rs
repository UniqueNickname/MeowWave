use super::*;
use crate::metadata::deezer::DiscoveryAlbum;

pub(in crate::catalog::metadata_api::discovery) mod ai_page;
pub(super) mod audit;
mod cross_credit;
mod localized;

fn label(title: &str, kind: Option<&str>) -> String {
    let normalized = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('’', "'");
    if kind == Some("single") {
        // Some storefronts display their product-type suffix as part of the
        // title. No musical version marker (cover, remix, deluxe) is removed.
        if let Some(title) = normalized.strip_suffix(" - single") {
            return title.to_owned();
        }
    }
    normalized
}

/// An artist's release list can contain a guest card sourced from one of
/// its credited tracks. Require the exact artist and provider-scoped IDs.
pub(super) fn page_credit(
    album: &DiscoveryAlbum,
    profile: &str,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
) -> bool {
    let Some(source) = groups::artist_source(profile) else {
        return false;
    };
    if saved::album_source(&album.id) != Some(source) {
        return false;
    }
    if album
        .artist
        .as_ref()
        .is_some_and(|artist| artist.id == profile)
    {
        return true;
    }
    tracks.iter().any(|track| {
        track.album.as_ref().is_some_and(|a| a.id == album.id)
            && DiscoveryEntity::Track.valid(&track.id)
            && DiscoveryEntity::Track.scoped(&track.id) == DiscoveryEntity::Album.scoped(&album.id)
            && std::iter::once(&track.artist)
                .chain(track.contributors.iter().flatten())
                .any(|credit| credit.id == profile)
    })
}

type Key = (String, time::Date, String);

fn key(album: &DiscoveryAlbum, primary: &str) -> Option<Key> {
    // A page may include compilations or releases by a different lead artist.
    if album.artist.as_ref()?.id != primary {
        return None;
    }
    display_key(album)
}

fn display_key(album: &DiscoveryAlbum) -> Option<Key> {
    let kind = album.release_type.as_deref()?;
    if !matches!(kind, "album" | "ep" | "single") {
        return None;
    }
    let date = time::Date::parse(
        album.release_date.as_deref()?,
        &time::format_description::well_known::Iso8601::DATE,
    )
    .ok()?;
    let title = label(&album.title, Some(kind));
    (!title.is_empty()).then(|| (title, date, kind.to_owned()))
}

#[cfg(test)]
pub(super) fn cards(
    albums: Vec<(DiscoveryAlbum, String)>,
    editions: &BTreeMap<String, String>,
) -> (Vec<DiscoveryAlbum>, BTreeMap<String, String>) {
    cards_with_choices(albums, editions, &BTreeMap::new(), &[])
}

pub(super) fn cards_with_choices(
    albums: Vec<(DiscoveryAlbum, String)>,
    editions: &BTreeMap<String, String>,
    titles: &BTreeMap<String, String>,
    vetoes: &[(String, String)],
) -> (Vec<DiscoveryAlbum>, BTreeMap<String, String>) {
    let mut known = HashSet::new();
    let albums: Vec<_> = albums
        .into_iter()
        .filter(|(album, _)| known.insert(album.id.clone()))
        .collect();
    let mut by_label = BTreeMap::<_, Vec<usize>>::new();
    let mut sources_by_edition = BTreeMap::<String, Vec<SourceId>>::new();
    for (index, (album, primary)) in albums.iter().enumerate() {
        if let Some(key) = key(album, primary) {
            by_label.entry(key).or_default().push(index);
        }
        if let (Some(edition), Some(source)) =
            (editions.get(&album.id), groups::artist_source(primary))
        {
            sources_by_edition
                .entry(edition.clone())
                .or_default()
                .push(source);
        }
    }

    let mut visual = BTreeMap::<usize, String>::new();
    let mut used_editions = HashSet::new();
    for candidates in by_label.values() {
        if candidates.len() < 2 {
            continue;
        }
        let covers = |key: &str| {
            candidates.iter().any(|&index| {
                let candidate = &albums[index].0.id;
                candidate == key
                    || editions
                        .get(candidate)
                        .is_some_and(|edition| editions.get(key) == Some(edition))
            })
        };
        if vetoes.iter().any(|(a, b)| covers(a) && covers(b)) {
            continue;
        }
        let verified: HashSet<_> = candidates
            .iter()
            .filter_map(|&i| editions.get(&albums[i].0.id))
            .collect();
        if verified.len() > 1 {
            continue;
        }
        let verified = verified.into_iter().next();
        if verified.is_some_and(|edition| {
            used_editions.contains(edition)
                || (titles.contains_key(edition)
                    && candidates
                        .iter()
                        .any(|&index| editions.get(&albums[index].0.id) != Some(edition)))
        }) {
            continue;
        }
        let mut direct_sources = std::collections::BTreeSet::new();
        let mut combined_sources: std::collections::BTreeSet<_> = verified
            .and_then(|edition| sources_by_edition.get(edition))
            .into_iter()
            .flatten()
            .copied()
            .collect();
        if !candidates.iter().all(|&i| {
            let (album, primary) = &albums[i];
            groups::artist_source(primary).is_some_and(|source| {
                direct_sources.insert(source)
                    && (editions.contains_key(&album.id) || combined_sources.insert(source))
            })
        }) {
            // Multiple candidates within a provider: don't select by label.
            continue;
        }
        let identity = verified
            .cloned()
            .unwrap_or_else(|| albums[candidates[0]].0.id.clone());
        if let Some(edition) = verified {
            used_editions.insert(edition.clone());
        }
        visual.extend(candidates.iter().map(|&index| (index, identity.clone())));
    }

    // Prefer the configured source order, but retain a permitted cover if
    // the first provider has none. Card equality is not release identity:
    // provider routes, saved rows and audio references are all unchanged.
    let mut positions = BTreeMap::<_, usize>::new();
    let mut output: Vec<DiscoveryAlbum> = Vec::new();
    let mut aliases = BTreeMap::new();
    for (index, (album, _)) in albums.into_iter().enumerate() {
        let identity = visual
            .remove(&index)
            .or_else(|| editions.get(&album.id).cloned())
            .unwrap_or_else(|| album.id.clone());
        if let Some(&row) = positions.get(&identity) {
            let selected = &mut output[row];
            let prior_title = crate::metadata::debug_enabled().then(|| selected.title.clone());
            super::super::release_presentation::prefer_title(&mut selected.title, &album.title);
            if let Some(prior_title) = prior_title {
                eprintln!("Artist release card: preferred={:?} id={} title={:?} alternate={:?} id={} title={:?} chosen_title={:?}",
                    saved::album_source(&selected.id), selected.id, prior_title,
                    saved::album_source(&album.id), album.id, album.title, selected.title);
            }
            // A confirmed guest alias can have sparse storefront metadata.
            // Borrow only absent classification from its proved edition.
            if editions
                .get(&selected.id)
                .is_some_and(|id| editions.get(&album.id) == Some(id))
            {
                if selected
                    .release_type
                    .as_deref()
                    .is_none_or(|kind| matches!(kind, "other" | "unknown"))
                    && album
                        .release_type
                        .as_deref()
                        .is_some_and(|kind| matches!(kind, "album" | "ep" | "single"))
                {
                    selected.release_type.clone_from(&album.release_type);
                }
                if selected.release_date.is_none() {
                    selected.release_date.clone_from(&album.release_date);
                }
            }
            aliases.insert(album.id, selected.id.clone());
            if selected.artwork.is_none() {
                selected.artwork = album.artwork;
            }
        } else {
            positions.insert(identity, output.len());
            output.push(album);
        }
    }
    for (component, title) in titles {
        if let Some(&row) = positions.get(component) {
            output[row].title.clone_from(title);
        }
    }
    (output, aliases)
}

#[cfg(test)]
mod tests;

type Sources<'a> = [(bool, u8, SourceId, &'a String)];

pub(super) async fn verify_variants(
    catalog: &Catalog,
    albums: &[(DiscoveryAlbum, String)],
    sources: &Sources<'_>,
    known: &BTreeMap<String, String>,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
    verification_budget: Duration,
    exhaustive: bool,
) -> (Vec<(String, String)>, bool) {
    use super::super::artist_groups::proof::{collect, RequestCache};

    let enabled: HashSet<_> = sources
        .iter()
        .filter(|(disabled, _, _, _)| !disabled)
        .map(|(_, _, _, key)| key.as_str())
        .collect();
    let mut labels = BTreeMap::<_, Vec<_>>::new();
    for (album, primary) in albums {
        if enabled.contains(primary.as_str()) {
            if let Some((label, date, kind)) = key(album, primary) {
                labels
                    .entry(label)
                    .or_default()
                    .push((album, primary, date, kind));
            }
        }
    }
    let mut planned = Vec::new();
    for peers in labels.values() {
        if peers.len() > 4 {
            continue;
        }
        for (i, (a, ak, ad, at)) in peers.iter().enumerate() {
            for (b, bk, bd, bt) in &peers[i + 1..] {
                let kind_diff = at != bt;
                let delta = (*ad - *bd).whole_days().abs();
                if known
                    .get(&a.id)
                    .is_some_and(|edition| known.get(&b.id) == Some(edition))
                {
                    continue;
                }
                if groups::artist_source(ak) != groups::artist_source(bk)
                    && ((delta == 1 && !kind_diff)
                        || (delta == 0
                            && kind_diff
                            && matches!(
                                (at.as_str(), bt.as_str()),
                                ("single", "ep") | ("ep", "single")
                            )))
                {
                    planned.push((kind_diff, *ad, *a, *b));
                }
            }
        }
    }
    // Bounded edition checks share one deadline and eight metadata slots.
    // Slower/blocked services never turn a displayed release into an error.
    planned.sort_by_key(|(kind_diff, day, _, _)| (!kind_diff, std::cmp::Reverse(*day)));
    let cache = RequestCache::for_release_cards();
    let started = tokio::time::Instant::now();
    // Give the assistant's required tracklist checks access to the provider
    // slots before the parallel fallback checks. If the model is unavailable,
    // the deterministic matcher still gets its full ordinary budget.
    let (ai, partial) = if exhaustive {
        Box::pin(ai_page::verify_all(
            catalog, albums, &enabled, known, &cache, tracks,
        ))
        .await
    } else {
        (
            Box::pin(ai_page::verify(
                catalog, albums, &enabled, known, &cache, tracks,
            ))
            .await,
            false,
        )
    };
    let deadline = if exhaustive || ai.reviewed.is_empty() {
        tokio::time::Instant::now() + verification_budget
    } else {
        started + verification_budget
    };
    let matching_labels = collect(
        planned
            .into_iter()
            .take(if exhaustive { usize::MAX } else { 12 })
            .map(|(_, _, a, b)| {
                let cache = &cache;
                async move {
                    tokio::time::timeout_at(deadline, async {
                        let (x, y) = tokio::join!(
                            cache.observed_release(catalog, a.artist.as_ref()?, &a.id),
                            cache.observed_release(catalog, b.artist.as_ref()?, &b.id),
                        );
                        let (mut x, mut y) = (x?, y?);
                        x.title = label(&x.title, Some(&x.kind));
                        y.title = label(&y.title, Some(&y.kind));
                        crate::catalog::artist_evidence::same_release_card_content(&x, &y)
                            .then(|| (a.id.clone(), b.id.clone()))
                    })
                    .await
                    .ok()
                    .flatten()
                }
            }),
    );
    let cross = async {
        if exhaustive {
            cross_credit::verify(catalog, albums, &enabled, known, tracks, &cache, deadline).await
        } else {
            (vec![], false)
        }
    };
    let (labels, translations, (cross, cross_partial)) = tokio::join!(
        matching_labels,
        localized::verify(catalog, albums, &enabled, known, &cache, deadline),
        cross,
    );
    (
        labels
            .into_iter()
            .flatten()
            .chain(translations)
            .filter(|(a, b)| !ai.reviewed.contains(&ai_page::pair_key(a, b)))
            .chain(ai.accepted)
            .chain(cross)
            .collect(),
        partial || cross_partial,
    )
}
