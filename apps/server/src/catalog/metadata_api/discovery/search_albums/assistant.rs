//! Reuse the artist-discography model review for search hits belonging to the same verified artist.
use super::*;
use crate::catalog::metadata_api::discovery::group_page::release_cards::ai_page;

#[derive(Default)]
pub(super) struct SearchReview {
    pub(super) reviewed: BTreeSet<(usize, usize)>,
    pub(super) accepted: Vec<(usize, usize)>,
}

pub(super) async fn review(
    catalog: &Catalog,
    result: &DiscoveryResult,
    remembered: &persisted::SearchDecisions,
    cache: &RequestCache,
    deadline: tokio::time::Instant,
) -> SearchReview {
    let indices: BTreeMap<_, _> = result
        .albums
        .iter()
        .enumerate()
        .map(|(index, album)| (album.id.as_str(), index))
        .collect();
    let albums: Vec<_> = result
        .albums
        .iter()
        .filter_map(|album| {
            source(album)?;
            Some((album.clone(), album.artist.as_ref()?.id.clone()))
        })
        .collect();
    let eligible = |a: &str, b: &str| {
        indices.get(a).zip(indices.get(b)).is_some_and(|(&i, &j)| {
            remembered.common_root(i, j).is_some() && !remembered.skip(i, j)
        })
    };
    let known = remembered.known_components(&result.albums);
    let ai = ai_page::verify_search(
        catalog,
        &albums,
        &known,
        cache,
        &result.tracks,
        eligible,
        deadline,
    )
    .await;
    let map = |(a, b): (String, String)| {
        let (&i, &j) = indices.get(a.as_str()).zip(indices.get(b.as_str()))?;
        Some((i.min(j), i.max(j)))
    };
    SearchReview {
        reviewed: ai.reviewed.into_iter().filter_map(map).collect(),
        accepted: ai.accepted.into_iter().filter_map(map).collect(),
    }
}
