use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::*;
use crate::{
    catalog::{artist_evidence::search_cards as proof, artwork::discovery::release_cover},
    metadata::deezer::DiscoveryAlbum,
};
use artist_groups::proof::{collect, RequestCache};

mod assistant;
mod persisted;

const PAIRS: usize = 12;
const LOCALIZED_SLOTS: usize = 4;

fn source(album: &DiscoveryAlbum) -> Option<SourceId> {
    use crate::catalog::artist_identity_groups::artist_source;
    use ScopedProvider::*;
    let source = match DiscoveryEntity::Album.scoped(&album.id) {
        Some(Monochrome) => SourceId::Monochrome,
        Some(Netease) => SourceId::Netease,
        Some(Bandcamp) => SourceId::Bandcamp,
        Some(Khinsider) => return None,
        None if DiscoveryEntity::Album.valid(&album.id) => SourceId::Deezer,
        None => return None,
    };
    (artist_source(&album.artist.as_ref()?.id) == Some(source)).then_some(source)
}

fn candidates(
    albums: &[DiscoveryAlbum],
    skip: impl Fn(usize, usize) -> bool,
) -> Vec<(usize, usize)> {
    let mut ranks = BTreeMap::new();
    let rows: Vec<_> = albums
        .iter()
        .enumerate()
        .filter_map(|(i, row)| {
            let provider = source(row)?;
            let rank: &mut usize = ranks.entry(provider).or_default();
            *rank += 1;
            Some((i, row, provider, *rank, proof::label(&row.title)))
        })
        .collect();
    let mut exact_candidates = Vec::new();
    let mut localized_candidates = Vec::new();
    for (position, (i, a, left, rank_a, label_a)) in rows.iter().enumerate() {
        for (j, b, right, rank_b, label_b) in &rows[position + 1..] {
            if left == right || label_a.is_empty() || label_b.is_empty() || skip(*i, *j) {
                continue;
            }
            let date = a.release_date.as_deref().zip(b.release_date.as_deref());
            let credits_agree = a
                .artist
                .as_ref()
                .zip(b.artist.as_ref())
                .is_some_and(|(x, y)| proof::label(&x.name) == proof::label(&y.name));
            let rank = rank_a + rank_b;
            if label_a == label_b {
                if credits_agree || *rank_a <= 2 && *rank_b <= 2 || label_a.chars().count() >= 12 {
                    exact_candidates.push(((!credits_agree, rank), (*i, *j)));
                }
            } else if proof::japanese_or_chinese(&a.title) != proof::japanese_or_chinese(&b.title)
                && date.map_or(*rank_a <= 2 && *rank_b <= 2, |(a, b)| a == b)
            {
                localized_candidates.push(((date.is_none(), !credits_agree, rank), (*i, *j)));
            }
        }
    }
    exact_candidates.sort_by_key(|(priority, _)| *priority);
    localized_candidates.sort_by_key(|(priority, _)| *priority);
    // Reserve a few checks for translated titles so unrelated exact labels
    // cannot exhaust the budget in a broad search. Keep the strongest exact
    // pair first, and borrow unused capacity from either queue.
    let mut exact = exact_candidates.into_iter().map(|(_, pair)| pair);
    let mut localized = localized_candidates.into_iter().map(|(_, pair)| pair);
    let mut pairs: Vec<_> = exact.by_ref().take(1).collect();
    pairs.extend(localized.by_ref().take(LOCALIZED_SLOTS));
    pairs.extend(exact.chain(localized).take(PAIRS - pairs.len()));
    pairs
}

#[cfg(test)]
pub(super) async fn deduplicate(catalog: &Catalog, result: &mut DiscoveryResult) {
    deduplicate_until(
        catalog,
        result,
        tokio::time::Instant::now() + Duration::from_secs(36),
    )
    .await;
}

pub(super) async fn deduplicate_until(
    catalog: &Catalog,
    result: &mut DiscoveryResult,
    deadline: tokio::time::Instant,
) {
    let mut ids = HashSet::new();
    result.albums.retain(|album| ids.insert(album.id.clone()));
    let remembered = persisted::SearchDecisions::load(catalog, &result.albums).await;
    let cache = RequestCache::for_release_cards();
    let review_deadline = deadline.min(tokio::time::Instant::now() + Duration::from_secs(14));
    let ai = Box::pin(assistant::review(
        catalog,
        result,
        &remembered,
        &cache,
        review_deadline,
    ))
    .await;
    let pairs = candidates(&result.albums, |i, j| {
        remembered.skip(i, j) || ai.reviewed.contains(&(i, j))
    });
    if pairs.is_empty() && ai.accepted.is_empty() {
        return collapse(result, &remembered.pairs, &remembered.titles);
    }
    let deadline = deadline.min(tokio::time::Instant::now() + Duration::from_secs(6));
    let settings = catalog.ai_settings().await;
    let albums = &result.albums;
    let matches = collect(pairs.into_iter().map(|(i, j)| {
        let cache = &cache;
        let settings = &settings;
        let known = remembered.common_root(i, j).is_some();
        async move {
            tokio::time::timeout_at(deadline, async {
                let (a, b) = (&albums[i], &albums[j]);
                if known && !crate::catalog::artist_evidence::manual::compatible_card_editions(a, b)
                {
                    return None;
                }
                let first = a.artist.as_ref()?;
                let second = b.artist.as_ref()?;
                let (x, y) = if known {
                    tokio::join!(
                        cache.observed_release(catalog, first, &a.id),
                        cache.observed_release(catalog, second, &b.id)
                    )
                } else {
                    tokio::join!(
                        cache.credited_release(catalog, &first.id, &a.id),
                        cache.credited_release(catalog, &second.id, &b.id)
                    )
                };
                let (x, y) = (x?, y?);
                let confirmed = match proof::compare(&x, &y) {
                    Some(proof::Match::Confirmed) => true,
                    Some(proof::Match::CoverRequired) => {
                        let (left, right) = tokio::join!(
                            release_cover::read(catalog, source(a)?, a.artwork.as_deref()?),
                            release_cover::read(catalog, source(b)?, b.artwork.as_deref()?),
                        );
                        left.zip(right).is_some_and(|(x, y)| x.matches(&y))
                    }
                    Some(proof::Match::TranslationReview) => {
                        if !known {
                            return None;
                        }
                        crate::ai::decisions::album(
                            &catalog.database,
                            settings.as_ref()?,
                            a,
                            b,
                            &x,
                            &y,
                        )
                        .await?
                    }
                    None if known
                        && crate::catalog::artist_evidence::ai_review::eligible(
                            &x,
                            &y,
                            &first.name,
                            &second.name,
                        ) =>
                    {
                        let settings = settings.as_ref()?;
                        let (left, right) = tokio::join!(
                            release_cover::read(catalog, source(a)?, a.artwork.as_deref()?),
                            release_cover::read(catalog, source(b)?, b.artwork.as_deref()?),
                        );
                        if !left.zip(right).is_some_and(|(x, y)| x.matches(&y)) {
                            return None;
                        }
                        crate::ai::decisions::album(&catalog.database, settings, a, b, &x, &y)
                            .await?
                    }
                    None => false,
                };
                confirmed.then_some((i, j))
            })
            .await
            .ok()
            .flatten()
        }
    }))
    .await
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let final_state = remembered
        .persist(
            catalog,
            &result.albums,
            ai.accepted.into_iter().chain(matches).collect(),
        )
        .await;
    collapse(result, &final_state.pairs, &final_state.titles);
}

fn collapse(
    result: &mut DiscoveryResult,
    matches: &BTreeSet<(usize, usize)>,
    titles: &BTreeMap<usize, (i64, String)>,
) {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in 0..result.albums.len() {
        // A-B plus B-C must not hide C if A-C lacks proof or conflicts.
        let mut compatible = groups
            .iter_mut()
            .filter(|group| group.iter().all(|&j| matches.contains(&(j, i))));
        if let Some(group) = compatible.next().filter(|_| compatible.next().is_none()) {
            group.push(i);
        } else {
            groups.push(vec![i]);
        }
    }
    let mut albums = Vec::with_capacity(groups.len());
    for group in groups {
        let mut card = result.albums[group[0]].clone();
        for &i in &group[1..] {
            let alias = &result.albums[i];
            result
                .release_card_aliases
                .insert(alias.id.clone(), card.id.clone());
            super::release_presentation::prefer_title(&mut card.title, &alias.title);
            if card.artwork.is_none() {
                card.artwork.clone_from(&alias.artwork);
            }
            if card.release_date.is_none() {
                card.release_date.clone_from(&alias.release_date);
            }
        }
        if let Some((_, title)) = group
            .iter()
            .filter_map(|index| titles.get(index))
            .max_by_key(|(revision, _)| revision)
        {
            card.title.clone_from(title);
        }
        albums.push(card);
    }
    result.albums = albums;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::DiscoveryArtist;

    fn album(id: &str, artist: &str, title: &str) -> DiscoveryAlbum {
        DiscoveryAlbum {
            import_track_count: None,
            id: id.into(),
            title: title.into(),
            artist: Some(DiscoveryArtist {
                id: artist.into(),
                name: "Composer".into(),
                artwork: None,
                release_count: None,
            }),
            artwork: None,
            release_date: Some("2024-02-07".into()),
            release_type: Some("album".into()),
        }
    }

    #[test]
    fn plans_exact_and_localized_candidates_without_using_name_as_proof() {
        let rows = [
            album("mc-a-11", "mc-b-4", "Score: Act 2"),
            album("12", "5", "Score Act 2"),
            album("ne-a-13", "ne-b-6", "スコア 第二幕"),
            album("ne-a-24", "ne-b-6", "Score Act 2 (Deluxe)"),
        ];
        let pairs = candidates(&rows, |_, _| false);
        assert_eq!(pairs[0], (0, 1));
        assert!(pairs.contains(&(0, 2)));
        assert!(!pairs.contains(&(0, 3)));
        assert!(!pairs.contains(&(2, 3)));
    }

    #[test]
    fn exact_and_dated_translated_pairs_are_considered_beyond_the_top_hits() {
        let mut rows = Vec::new();
        for i in 0..4 {
            let mut a = album(
                &format!("mc-a-{}", i + 10),
                "mc-b-2",
                &format!("Unrelated {i}"),
            );
            a.release_date = Some("2010-01-01".into());
            rows.push(a);
            let mut b = album(&format!("ne-a-{}", i + 30), "ne-b-3", &format!("別作品{i}"));
            b.release_date = Some("2026-01-01".into());
            rows.push(b);
        }
        rows.push(album("mc-a-100", "mc-b-5", "Example Full Soundtrack"));
        let mut b = album("ne-a-200", "ne-b-7", "中文原声带");
        b.artist.as_mut().unwrap().name = "作曲家".into();
        rows.push(b);
        rows.push(album("300", "9", "Example Full Soundtrack"));
        let pairs = candidates(&rows, |_, _| false);
        assert!(pairs.contains(&(8, 9)));
        assert!(pairs.contains(&(8, 10)));
        assert!(!pairs.contains(&(0, 1)));
    }

    #[test]
    fn collapses_only_mutually_verified_members_preserving_routes_and_artwork() {
        let mut result = DiscoveryResult {
            albums: vec![
                album("mc-a-1", "mc-b-4", "Score"),
                album("2", "5", "Score"),
                album("ne-a-3", "ne-b-6", "Score"),
            ],
            ..Default::default()
        };
        result.albums[1].artwork = Some("source-cover".into());
        let mut disputed = result.clone();
        collapse(
            &mut disputed,
            &BTreeSet::from([(0, 1), (1, 2)]),
            &BTreeMap::new(),
        );
        assert_eq!(disputed.albums.len(), 2);
        assert_eq!(disputed.albums[1].id, "ne-a-3");
        collapse(
            &mut result,
            &BTreeSet::from([(0, 1), (0, 2), (1, 2)]),
            &BTreeMap::new(),
        );
        assert_eq!(result.albums.len(), 1);
        assert_eq!(result.albums[0].id, "mc-a-1");
        assert_eq!(result.albums[0].artwork.as_deref(), Some("source-cover"));
        assert_eq!(result.release_card_aliases["2"], "mc-a-1");
        assert_eq!(result.release_card_aliases["ne-a-3"], "mc-a-1");
    }
}
