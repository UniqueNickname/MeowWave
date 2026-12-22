//! Additional candidate discovery on the linked artist's discography.
use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::artist_evidence::{ai_review, search_cards};

type Pair<'a> = (&'a DiscoveryAlbum, &'a DiscoveryAlbum, SourceId, SourceId);
const PAIR_LIMIT: usize = 48;

fn plan<'a>(
    albums: &'a [(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
) -> Vec<Pair<'a>> {
    let mut seen = HashSet::new();
    let mut days = BTreeMap::<time::Date, Vec<_>>::new();
    for (album, primary) in albums {
        let Some(source) =
            groups::artist_source(primary).filter(|_| enabled.contains(primary.as_str()))
        else {
            continue;
        };
        let Some((label, date, kind)) = key(album, primary) else {
            continue;
        };
        if seen.insert(album.id.as_str()) {
            days.entry(date)
                .or_default()
                .push((album, source, label, kind));
        }
    }
    let mut pairs = Vec::new();
    for (&date, rows) in &days {
        for gap in 0..=7 {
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
                    if known.contains_key(&a.id) && known.contains_key(&b.id) {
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
                    if gap > 1
                        && (date.year() != near.year()
                            || (!same && (ka == "single" || kb == "single")))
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
    while result.len() < PAIR_LIMIT {
        let next = [translated.next(), exact.next()];
        if next.iter().all(Option::is_none) {
            break;
        }
        for next in next.into_iter().flatten() {
            if result.len() < PAIR_LIMIT {
                result.push(next.1);
            }
        }
    }
    result
}

/// An unavailable detailed list is not a negative vote. If both lists are
/// present, a concrete conflicting recording/version/duration is a veto.
async fn accepts_card(
    catalog: &Catalog,
    cache: &RequestCache,
    pair: Pair<'_>,
    deadline: tokio::time::Instant,
) -> bool {
    let (a, b, _, _) = pair;
    let load = async {
        let (Some(left), Some(right)) = (a.artist.as_ref(), b.artist.as_ref()) else {
            return false;
        };
        let (x, y) = tokio::join!(
            cache.observed_release(catalog, left, &a.id),
            cache.observed_release(catalog, right, &b.id)
        );
        let (Some(x), Some(y)) = (x, y) else {
            log_pair(pair, "model_accepted_card_tracklist_unavailable");
            return true;
        };
        if let Some(reason) = ai_review::semantic_rejection(&x, &y, &left.name, &right.name) {
            if crate::metadata::debug_enabled() {
                eprintln!("ai album-page: pair {}/{} rejected={reason}", a.id, b.id);
            }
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
            log_pair(pair, "model_accepted_card_metadata_deadline");
            true
        }
    }
}

fn log_pair((a, b, _, _): Pair<'_>, outcome: &str) {
    if crate::metadata::debug_enabled() {
        eprintln!("ai album-page: pair {}/{} outcome={outcome}", a.id, b.id);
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
    let candidates = plan(albums, enabled, known);
    if crate::metadata::debug_enabled() {
        eprintln!(
            "ai album-page: cards={} candidates={} submitted={}",
            albums.len(),
            candidates.len(),
            candidates.len()
        );
    }
    let reviews: Vec<_> = candidates.iter().map(|(a, b, _, _)| (*a, *b)).collect();
    let Some(yes) =
        crate::ai::decisions::album_page(&catalog.database, &settings, &reviews, tracks).await
    else {
        return Review::default();
    };
    let reviewed = candidates
        .iter()
        .map(|(a, b, _, _)| pair_key(&a.id, &b.id))
        .collect();
    let accepted: Vec<_> = yes.into_iter().map(|i| candidates[i]).collect();
    if crate::metadata::debug_enabled() {
        eprintln!("ai album-page: model_accepted={}", accepted.len());
    }
    let mut counts = BTreeMap::new();
    for (a, b, sa, sb) in &accepted {
        *counts.entry((&a.id, *sb)).or_insert(0usize) += 1;
        *counts.entry((&b.id, *sa)).or_insert(0usize) += 1;
    }
    let selected: Vec<_> = accepted
        .into_iter()
        .filter(|(a, b, sa, sb)| counts[&(&a.id, *sb)] == 1 && counts[&(&b.id, *sa)] == 1)
        .collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let checked = collect(
        selected
            .iter()
            .map(|&pair| async move { accepts_card(catalog, cache, pair, deadline).await }),
    )
    .await;
    let accepted = selected
        .into_iter()
        .zip(checked)
        .filter(|(_, ok)| *ok)
        .map(|((a, b, _, _), _)| (a.id.clone(), b.id.clone()))
        .collect();
    Review { reviewed, accepted }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::DiscoveryArtist;
    fn row(id: &str, owner: &str, title: &str, day: &str) -> (DiscoveryAlbum, String) {
        (
            DiscoveryAlbum {
                id: id.into(),
                title: title.into(),
                artist: Some(DiscoveryArtist {
                    id: owner.into(),
                    name: "Artist".into(),
                    artwork: None,
                    release_count: None,
                }),
                artwork: None,
                release_date: Some(day.into()),
                release_type: Some("single".into()),
            },
            owner.into(),
        )
    }
    #[test]
    fn exact_titles_with_regional_date_drift_are_nominated_but_not_other_reissues() {
        let rows = vec![
            row("101", "11", "MOSTRO", "2026-02-04"),
            row("ne-a-21", "ne-b-22", "MOSTRO", "2026-02-10"),
            row("ne-a-22", "ne-b-22", "MOSTRO", "2026-02-20"),
        ];
        let enabled = HashSet::from(["11", "ne-b-22"]);
        let pairs = plan(&rows, &enabled, &BTreeMap::new());
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].1.id, "ne-a-21");
    }

    #[test]
    fn a_busy_day_and_next_day_do_not_exclude_translated_candidates() {
        let rows = vec![
            row("101", "11", "Reimei Compass", "2026-02-04"),
            row("102", "11", "Nightbreak", "2026-02-04"),
            row("ne-a-21", "ne-b-22", "黎明Compass", "2026-02-05"),
            row("ne-a-22", "ne-b-22", "Nightbreak", "2026-02-05"),
        ];
        let enabled = HashSet::from(["11", "ne-b-22"]);
        let pairs = plan(&rows, &enabled, &BTreeMap::new());
        assert!(pairs
            .iter()
            .any(|(a, b, _, _)| a.id == "101" && b.id == "ne-a-21"));
        assert!(pairs
            .iter()
            .any(|(a, b, _, _)| a.id == "102" && b.id == "ne-a-22"));
        assert!(plan(&rows, &HashSet::from(["11"]), &BTreeMap::new()).is_empty());
    }
}
