//! Additional candidate discovery on the linked artist's discography.
use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::artist_evidence::{ai_review, search_cards};

type Pair<'a> = (&'a DiscoveryAlbum, &'a DiscoveryAlbum, SourceId, SourceId);
const PAIR_LIMIT: usize = crate::ai::decisions::PAGE_PAIR_LIMIT;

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
                    if gap > 1
                        && (date.year() != near.year()
                            || (!same && !localized && (ka == "single" || kb == "single")))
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
        if let Some(reason) = ai_review::semantic_rejection(&x, &y, &left.name, &right.name) {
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
            log_pair(pair, "model_accepted_card_metadata_deadline");
            true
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
    let mut candidates = plan(albums, enabled, known);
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
    let Some(yes) =
        crate::ai::decisions::album_page(&catalog.database, &settings, &reviews, tracks).await
    else {
        return Review::default();
    };
    let reviewed = candidates
        .iter()
        .map(|(a, b, _, _)| pair_key(&a.id, &b.id))
        .collect();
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
    if crate::metadata::debug_enabled() {
        eprintln!("ai album-page: structurally_selected={}", selected.len());
    }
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
    #[test]
    fn translated_single_can_have_two_regionally_different_release_days() {
        let rows = vec![
            row("267121032", "11", "Ashura-chan", "2021-10-26"),
            row("ne-a-135367182", "ne-b-22", "阿修羅ちゃん", "2021-10-28"),
            row(
                "ne-a-245701043",
                "ne-b-22",
                "阿修羅ちゃん (Cover)",
                "2021-10-28",
            ),
            row("ne-a-135367183", "ne-b-22", "阿修羅ちゃん", "2021-11-15"),
        ];
        let pairs = plan(&rows, &HashSet::from(["11", "ne-b-22"]), &BTreeMap::new());
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].1.id, "ne-a-135367182");
    }

    #[test]
    fn long_discography_is_not_truncated_to_the_first_48_pairs() {
        let mut rows = Vec::new();
        let start = time::Date::from_calendar_date(2010, time::Month::January, 1).unwrap();
        for i in 0..80 {
            let day = (start + time::Duration::days(i * 14)).to_string();
            rows.push(row(
                &format!("{}", 1000 + i),
                "11",
                &format!("Soundtrack {i}"),
                &day,
            ));
            rows.push(row(
                &format!("ne-a-{}", 2000 + i),
                "ne-b-22",
                &format!("原声音乐 {i}"),
                &day,
            ));
        }
        let enabled = HashSet::from(["11", "ne-b-22"]);
        let pairs = plan(&rows, &enabled, &BTreeMap::new());
        assert_eq!(pairs.len(), 80);
        assert!(pairs.len() <= PAIR_LIMIT);
    }

    #[test]
    fn established_editions_do_not_waste_review_slots_on_occupied_sources() {
        let rows = vec![
            row("101", "11", "Soundtrack", "2026-02-04"),
            row("mc-a-21", "mc-b-22", "Soundtrack", "2026-02-04"),
            row("ne-a-31", "ne-b-33", "原声音乐", "2026-02-04"),
            row("ne-a-32", "ne-b-33", "原声音乐", "2026-02-04"),
        ];
        let enabled = HashSet::from(["11", "mc-b-22", "ne-b-33"]);
        let known = BTreeMap::from([
            ("101".into(), "101".into()),
            ("ne-a-31".into(), "101".into()),
        ]);
        let pairs = plan(&rows, &enabled, &known);
        assert!(!pairs
            .iter()
            .any(|(a, b, _, _)| pair_key(&a.id, &b.id) == pair_key("101", "ne-a-32")));
        assert!(pairs
            .iter()
            .any(|(a, b, _, _)| pair_key(&a.id, &b.id) == pair_key("mc-a-21", "ne-a-31")));
    }
}
