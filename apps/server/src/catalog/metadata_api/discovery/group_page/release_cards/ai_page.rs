//! Additional candidate discovery on the linked artist's discography.
use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::artist_evidence::{ai_review, search_cards};

mod embedded;
mod review;
use embedded::embedded_title;
pub(in crate::catalog::metadata_api::discovery) use review::{pair_key, Review};

type Pair<'a> = (&'a DiscoveryAlbum, &'a DiscoveryAlbum, SourceId, SourceId);
const PAIR_LIMIT: usize = crate::ai::decisions::PAGE_PAIR_LIMIT;

fn plan<'a>(
    albums: &'a [(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
) -> Vec<Pair<'a>> {
    plan_scoped(albums, enabled, known, tracks, false, |_, _| true)
}

fn plan_scoped<'a>(
    albums: &'a [(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
    search: bool,
    eligible: impl Fn(&str, &str) -> bool,
) -> Vec<Pair<'a>> {
    let mut seen = HashSet::new();
    let mut days = BTreeMap::<time::Date, Vec<_>>::new();
    for (album, primary) in albums {
        let Some(source) =
            groups::artist_source(primary).filter(|_| enabled.contains(primary.as_str()))
        else {
            continue;
        };
        if !page_credit(album, primary, tracks) {
            continue;
        }
        let Some((label, date, kind)) = display_key(album) else {
            continue;
        };
        if seen.insert(album.id.as_str()) {
            days.entry(date)
                .or_default()
                .push((album, source, label, kind));
        }
    }
    // A previously confirmed edition already occupies provider slots. Do not
    // spend model capacity on impossible alternatives or select a competing
    // release of the same source. The transactional writer still checks vetoes.
    let mut component_sources = BTreeMap::<&str, std::collections::BTreeSet<SourceId>>::new();
    for (id, component) in known {
        if let Some(source) = saved::album_source(id) {
            component_sources
                .entry(component.as_str())
                .or_default()
                .insert(source);
        }
    }
    // Avoid nominating competing reissues from the same storefront.
    let mut singles = BTreeMap::new();
    for (_, source, title, kind) in days.values().flatten() {
        if kind == "single" {
            *singles.entry((source, title)).or_insert(0usize) += 1;
        }
    }
    let mut pairs = Vec::new();
    for (&date, rows) in &days {
        for gap in 0..=31 {
            let Some(near) = date.checked_add(time::Duration::days(gap)) else {
                continue;
            };
            let Some(others) = days.get(&near) else {
                continue;
            };
            for (i, (a, sa, la, ka)) in rows.iter().enumerate() {
                for (b, sb, lb, kb) in others.iter().skip(if date == near { i + 1 } else { 0 }) {
                    if sa == sb
                        || !eligible(&a.id, &b.id)
                        || known
                            .get(&a.id)
                            .is_some_and(|id| known.get(&b.id) == Some(id))
                    {
                        continue;
                    }
                    let left = known
                        .get(&a.id)
                        .and_then(|key| component_sources.get(key.as_str()));
                    let right = known
                        .get(&b.id)
                        .and_then(|key| component_sources.get(key.as_str()));
                    if left.is_some_and(|sources| sources.contains(sb))
                        || right.is_some_and(|sources| sources.contains(sa))
                        || left.zip(right).is_some_and(|(x, y)| !x.is_disjoint(y))
                    {
                        continue;
                    }
                    let kind_ok = ka == kb
                        || matches!(
                            (ka.as_str(), kb.as_str()),
                            ("album", "ep") | ("ep", "album") | ("single", "ep") | ("ep", "single")
                        );
                    let localized = search_cards::japanese_or_chinese(&a.title)
                        != search_cards::japanese_or_chinese(&b.title);
                    let same = search_cards::label(&a.title) == search_cards::label(&b.title);
                    let ep_variant = matches!(
                        (ka.as_str(), kb.as_str()),
                        ("ep", "single") | ("single", "ep")
                    );
                    let embedded = embedded_title(&a.title, &b.title);
                    let regional_single = ka == "single"
                        && kb == "single"
                        && la == lb
                        && singles.get(&(sa, la)) == Some(&1)
                        && singles.get(&(sb, lb)) == Some(&1);
                    if (gap > 7 && !regional_single && !(ep_variant && localized) && !embedded)
                        || (gap > 1
                            && ((date.year() != near.year() && !embedded)
                                || (!same && !localized && (ka == "single" || kb == "single"))))
                    {
                        continue;
                    }
                    if !search
                        && la == lb
                        && ka == kb
                        && date == near
                        && rows
                            .iter()
                            .filter(|(_, source, title, kind)| {
                                source == sa && title == la && kind == ka
                            })
                            .count()
                            == 1
                        && rows
                            .iter()
                            .filter(|(_, source, title, kind)| {
                                source == sb && title == lb && kind == kb
                            })
                            .count()
                            == 1
                        && !known.contains_key(&a.id)
                        && !known.contains_key(&b.id)
                        && albums
                            .iter()
                            .any(|(card, profile)| card.id == a.id && key(card, profile).is_some())
                        && albums
                            .iter()
                            .any(|(card, profile)| card.id == b.id && key(card, profile).is_some())
                    {
                        // The existing same-day title projection covers these.
                        continue;
                    }
                    if kind_ok
                        && (same || localized || date == near)
                        && ai_review::card_versions_compatible(&a.title, &b.title)
                    {
                        pairs.push((
                            (
                                if same {
                                    0
                                } else if localized {
                                    1
                                } else {
                                    2
                                },
                                date != near,
                                std::cmp::Reverse(date),
                                &a.id,
                                &b.id,
                            ),
                            (*a, *b, *sa, *sb),
                        ));
                    }
                }
            }
        }
    }
    pairs.sort_by_key(|(rank, _)| *rank);
    let (exact, translated): (Vec<_>, Vec<_>) =
        pairs.into_iter().partition(|(rank, _)| rank.0 == 0);
    let mut exact = exact.into_iter();
    let mut translated = translated.into_iter();
    let mut result = Vec::new();
    loop {
        let next = [translated.next(), exact.next()];
        if next.iter().all(Option::is_none) {
            break;
        }
        for next in next.into_iter().flatten() {
            result.push(next.1);
        }
    }
    result
}

pub(super) async fn verify(
    catalog: &Catalog,
    albums: &[(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    cache: &RequestCache,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
) -> Review {
    let Some(settings) = catalog.ai_settings().await else {
        return Review::default();
    };
    let profiles: BTreeMap<_, _> = albums
        .iter()
        .filter(|(album, profile)| page_credit(album, profile, tracks))
        .map(|(album, profile)| (album.id.as_str(), profile.as_str()))
        .collect();
    let candidates = plan(albums, enabled, known, tracks);
    review::run(
        catalog, &settings, candidates, &profiles, cache, tracks, None,
    )
    .await
}

/// Import review walks every planned candidate batch instead of limiting
/// the analysis to the first visible page-sized batch. Require full metadata.
pub(super) async fn verify_all(
    catalog: &Catalog,
    albums: &[(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    cache: &RequestCache,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
) -> (Review, bool) {
    let Some(settings) = catalog.ai_settings().await else {
        return (Review::default(), false);
    };
    let profiles: BTreeMap<_, _> = albums
        .iter()
        .filter(|(album, profile)| page_credit(album, profile, tracks))
        .map(|(album, profile)| (album.id.as_str(), profile.as_str()))
        .collect();
    let candidates = plan_scoped(albums, enabled, known, tracks, true, |_, _| true);
    let mut aggregate = Review::default();
    let mut partial = false;
    for batch in candidates.chunks(PAIR_LIMIT) {
        let result = Box::pin(review::run(
            catalog,
            &settings,
            batch.to_vec(),
            &profiles,
            cache,
            tracks,
            Some(tokio::time::Instant::now() + Duration::from_secs(40)),
        ))
        .await;
        partial |= result.reviewed.len() != batch.len();
        aggregate.reviewed.extend(result.reviewed);
        aggregate.accepted.extend(result.accepted);
    }
    // A competing same-source match split across model batches must not
    // become an arbitrary persisted edge depending on batch order.
    let mut slots = BTreeMap::new();
    for (a, b) in &aggregate.accepted {
        *slots
            .entry((a.clone(), saved::album_source(b)))
            .or_insert(0usize) += 1;
        *slots
            .entry((b.clone(), saved::album_source(a)))
            .or_insert(0usize) += 1;
    }
    aggregate.accepted.retain(|(a, b)| {
        slots[&(a.clone(), saved::album_source(b))] == 1
            && slots[&(b.clone(), saved::album_source(a))] == 1
    });
    (aggregate, partial)
}

/// Scope every candidate to a verified artist group and the current search
/// hits. Unlike a discography preview, global search needs the full tracklists
/// before creating a new durable release edge.
pub(in crate::catalog::metadata_api::discovery) async fn verify_search(
    catalog: &Catalog,
    albums: &[(DiscoveryAlbum, String)],
    known: &BTreeMap<String, String>,
    cache: &RequestCache,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
    eligible: impl Fn(&str, &str) -> bool,
    deadline: tokio::time::Instant,
) -> Review {
    let Some(settings) = catalog.ai_settings().await else {
        return Review::default();
    };
    let profiles: BTreeMap<_, _> = albums
        .iter()
        .map(|(album, profile)| (album.id.as_str(), profile.as_str()))
        .collect();
    let enabled = profiles.values().copied().collect();
    let candidates = plan_scoped(albums, &enabled, known, tracks, true, eligible);
    review::run(
        catalog,
        &settings,
        candidates,
        &profiles,
        cache,
        tracks,
        Some(deadline),
    )
    .await
}

#[cfg(test)]
mod tests;
