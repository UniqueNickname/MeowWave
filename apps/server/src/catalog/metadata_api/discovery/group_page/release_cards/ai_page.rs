//! Additional candidate discovery on the linked artist's discography.
use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::artist_evidence::{ai_review, search_cards};

mod embedded;
use embedded::embedded_title;

type Pair<'a> = (&'a DiscoveryAlbum, &'a DiscoveryAlbum, SourceId, SourceId);
const PAIR_LIMIT: usize = crate::ai::decisions::PAGE_PAIR_LIMIT;

fn plan<'a>(
    albums: &'a [(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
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
                    if (gap > 7 && !(ep_variant && localized) && !embedded)
                        || (gap > 1
                            && ((date.year() != near.year() && !embedded)
                                || (!same && !localized && (ka == "single" || kb == "single"))))
                    {
                        continue;
                    }
                    if la == lb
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

fn requires_full_tracklist(pair: Pair<'_>, profiles: &BTreeMap<&str, &str>) -> bool {
    let (a, b, _, _) = pair;
    let guest = |album: &DiscoveryAlbum| {
        profiles.get(album.id.as_str()).is_some_and(|profile| {
            !album
                .artist
                .as_ref()
                .is_some_and(|artist| artist.id == *profile)
        })
    };
    guest(a)
        || guest(b)
        || display_key(a)
            .zip(display_key(b))
            .is_some_and(|((_, x, _), (_, y, _))| {
                (x - y).whole_days().abs() > 7 || x.year() != y.year()
            })
}

/// An unavailable detailed list is not a negative vote. If both lists are
/// present, a concrete conflicting recording/version/duration is a veto.
async fn accepts_card(
    catalog: &Catalog,
    cache: &RequestCache,
    pair: Pair<'_>,
    profiles: &BTreeMap<&str, &str>,
    focused: bool,
    deadline: tokio::time::Instant,
) -> bool {
    let (a, b, _, _) = pair;
    let Some((&left_profile, &right_profile)) =
        profiles.get(a.id.as_str()).zip(profiles.get(b.id.as_str()))
    else {
        return false;
    };
    let guest = |album: &DiscoveryAlbum, profile: &str| {
        !album
            .artist
            .as_ref()
            .is_some_and(|artist| artist.id == profile)
    };
    let left_guest = guest(a, left_profile);
    let right_guest = guest(b, right_profile);
    let requires_tracklist = focused || requires_full_tracklist(pair, profiles);
    let load = async {
        let (Some(left), Some(right)) = (a.artist.as_ref(), b.artist.as_ref()) else {
            return false;
        };
        let (x, y) = tokio::join!(
            async {
                if left_guest {
                    if let Some(release) =
                        cache.credited_release(catalog, left_profile, &a.id).await
                    {
                        return Some(release);
                    }
                }
                cache.observed_release(catalog, left, &a.id).await
            },
            async {
                if right_guest {
                    if let Some(release) =
                        cache.credited_release(catalog, right_profile, &b.id).await
                    {
                        return Some(release);
                    }
                }
                cache.observed_release(catalog, right, &b.id).await
            }
        );
        let (Some(x), Some(y)) = (x, y) else {
            if requires_tracklist {
                log_pair(pair, "required_tracklist_unavailable");
                return false;
            }
            log_pair(pair, "model_accepted_card_tracklist_unavailable");
            return true;
        };
        if crate::metadata::debug_enabled() {
            for (l, r) in x
                .tracks
                .iter()
                .zip(&y.tracks)
                .filter(|(l, r)| l.duration_ms.abs_diff(r.duration_ms) > 1_500)
                .take(5)
            {
                eprintln!("ai album-page: track duration left_album={:?} left_track={:?} left_ms={} right_album={:?} right_track={:?} right_ms={} delta_ms={} limit_ms={}",
                    a.title, l.title, l.duration_ms, b.title, r.title, r.duration_ms,
                    l.duration_ms.abs_diff(r.duration_ms), ai_review::SEMANTIC_DURATION_TOLERANCE_MS);
            }
        }
        if let Some(reason) = ai_review::semantic_rejection_with_regional_date(
            &x,
            &y,
            &left.name,
            &right.name,
            embedded_title(&a.title, &b.title),
        ) {
            log_pair(pair, &format!("rejected={reason}"));
            return false;
        }
        log_pair(
            pair,
            if ai_review::strong_track_list(&x, &y) {
                "model_accepted_and_strong_tracklist"
            } else {
                "model_accepted_and_tracklist_checked"
            },
        );
        true
    };
    match tokio::time::timeout_at(deadline, load).await {
        Ok(allowed) => allowed,
        Err(_) => {
            if requires_tracklist {
                log_pair(pair, "required_tracklist_metadata_deadline");
                false
            } else {
                log_pair(pair, "model_accepted_card_metadata_deadline");
                true
            }
        }
    }
}

fn log_pair((a, b, left, right): Pair<'_>, outcome: &str) {
    if crate::metadata::debug_enabled() {
        eprintln!(
            "ai album-page: left={left:?} id={} title={:?} date={:?} right={right:?} id={} title={:?} date={:?} outcome={outcome}",
            a.id, a.title, a.release_date, b.id, b.title, b.release_date
        );
    }
}

#[derive(Default)]
pub(super) struct Review {
    pub(super) reviewed: HashSet<(String, String)>,
    pub(super) accepted: Vec<(String, String)>,
}

pub(super) fn pair_key(a: &str, b: &str) -> (String, String) {
    if a < b {
        (a.into(), b.into())
    } else {
        (b.into(), a.into())
    }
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
    let mut candidates = plan(albums, enabled, known, tracks);
    let total = candidates.len();
    candidates.truncate(PAIR_LIMIT);
    if crate::metadata::debug_enabled() {
        eprintln!(
            "ai album-page: cards={} candidates={} submitted={}",
            albums.len(),
            total,
            candidates.len()
        );
    }
    let reviews: Vec<_> = candidates.iter().map(|(a, b, _, _)| (*a, *b)).collect();
    let Some(mut yes) =
        crate::ai::decisions::album_page(&catalog.database, &settings, &reviews, tracks).await
    else {
        return Review::default();
    };
    let reviewed = candidates
        .iter()
        .map(|(a, b, _, _)| pair_key(&a.id, &b.id))
        .collect();
    let selected_indices: HashSet<_> = yes.iter().copied().collect();
    let mut occupied = std::collections::BTreeSet::new();
    for &index in &yes {
        let (a, b, sa, sb) = candidates[index];
        occupied.insert((a.id.as_str(), sb));
        occupied.insert((b.id.as_str(), sa));
    }
    let focused: Vec<_> = candidates
        .iter()
        .enumerate()
        .filter(|(i, (a, b, sa, sb))| {
            !selected_indices.contains(i)
                && !occupied.contains(&(a.id.as_str(), *sb))
                && !occupied.contains(&(b.id.as_str(), *sa))
                && embedded_title(&a.title, &b.title)
        })
        .map(|(i, _)| i)
        .take(8)
        .collect();
    let mut focused_accepted = HashSet::new();
    if !focused.is_empty() {
        let retry: Vec<_> = focused
            .iter()
            .map(|&i| {
                let (a, b, _, _) = candidates[i];
                (a, b)
            })
            .collect();
        if let Ok(Some(accepted)) = tokio::time::timeout(
            Duration::from_secs(5),
            crate::ai::decisions::album_page_focused(&catalog.database, &settings, &retry, tracks),
        )
        .await
        {
            for index in accepted {
                let original = focused[index];
                focused_accepted.insert(original);
                yes.push(original);
                log_pair(candidates[original], "model_selected_on_focused_review");
            }
        }
    }
    let selected_indices: HashSet<_> = yes.iter().copied().collect();
    for (index, &pair) in candidates.iter().enumerate() {
        log_pair(
            pair,
            if selected_indices.contains(&index) {
                "model_selected"
            } else {
                "model_not_selected"
            },
        );
    }
    let accepted: Vec<_> = yes
        .into_iter()
        .map(|i| (candidates[i], focused_accepted.contains(&i)))
        .collect();
    if crate::metadata::debug_enabled() {
        eprintln!("ai album-page: model_accepted={}", accepted.len());
    }
    let mut counts = BTreeMap::new();
    for ((a, b, sa, sb), _) in &accepted {
        *counts.entry((&a.id, *sb)).or_insert(0usize) += 1;
        *counts.entry((&b.id, *sa)).or_insert(0usize) += 1;
    }
    let mut selected: Vec<_> = accepted
        .into_iter()
        .filter(|((a, b, sa, sb), _)| counts[&(&a.id, *sb)] == 1 && counts[&(&b.id, *sa)] == 1)
        .collect();
    selected
        .sort_by_key(|(pair, focused)| !(*focused || requires_full_tracklist(*pair, &profiles)));
    if crate::metadata::debug_enabled() {
        eprintln!("ai album-page: structurally_selected={}", selected.len());
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let profiles = &profiles;
    let checked = collect(selected.iter().map(|&(pair, focused)| async move {
        accepts_card(catalog, cache, pair, profiles, focused, deadline).await
    }))
    .await;
    let accepted = selected
        .into_iter()
        .zip(checked)
        .filter(|(_, ok)| *ok)
        .map(|(((a, b, _, _), _), _)| (a.id.clone(), b.id.clone()))
        .collect();
    Review { reviewed, accepted }
}

#[cfg(test)]
mod tests;
