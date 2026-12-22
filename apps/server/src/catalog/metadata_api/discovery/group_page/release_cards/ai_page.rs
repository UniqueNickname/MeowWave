//! Additional candidate discovery on the linked artist's discography.
use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::{
    artist_evidence::{ai_review, search_cards, Release},
    artwork::discovery::release_cover,
};

type Pair<'a> = (&'a DiscoveryAlbum, &'a DiscoveryAlbum, SourceId, SourceId);
const PAIR_LIMIT: usize = 28;
const BATCH_LIMIT: usize = 8;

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
        for (near, others) in [
            (date, Some(rows)),
            (
                date.next_day().unwrap_or(date),
                date.next_day().and_then(|d| days.get(&d)),
            ),
        ] {
            let Some(others) = others else { continue };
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
                    let same = la == lb;
                    if same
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
                    if kind_ok && (same || localized) {
                        pairs.push((
                            (!same, date != near, std::cmp::Reverse(date), &a.id, &b.id),
                            (*a, *b, *sa, *sb),
                        ));
                    }
                }
            }
        }
    }
    pairs.sort_by(|(a, _), (b, _)| a.cmp(b));
    let (exact, translated): (Vec<_>, Vec<_>) = pairs.into_iter().partition(|(rank, _)| !rank.0);
    let mut exact = exact.into_iter();
    let mut translated = translated.into_iter();
    let mut result = Vec::new();
    while result.len() < PAIR_LIMIT {
        for next in [translated.next(), exact.next()].into_iter().flatten() {
            if result.len() < PAIR_LIMIT {
                result.push(next.1);
            }
        }
        if exact.len() == 0 && translated.len() == 0 {
            break;
        }
    }
    result
}

async fn observed(
    catalog: &Catalog,
    cache: &RequestCache,
    pair: Pair<'_>,
) -> Option<(Release, Release)> {
    let (a, b, sa, sb) = pair;
    let left = a.artist.as_ref()?;
    let right = b.artist.as_ref()?;
    let (x, y) = tokio::join!(
        cache.observed_release(catalog, left, &a.id),
        cache.observed_release(catalog, right, &b.id)
    );
    let (x, y) = (x?, y?);
    if !ai_review::eligible(&x, &y, &left.name, &right.name) {
        return None;
    }
    let (art_a, art_b) = tokio::join!(
        release_cover::read(catalog, sa, a.artwork.as_deref()?),
        release_cover::read(catalog, sb, b.artwork.as_deref()?)
    );
    art_a
        .zip(art_b)
        .is_some_and(|(a, b)| a.matches(&b))
        .then_some((x, y))
}

pub(super) async fn verify(
    catalog: &Catalog,
    albums: &[(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    cache: &RequestCache,
    deadline: tokio::time::Instant,
) -> Vec<(String, String)> {
    let Some(settings) = catalog.ai_settings().await else {
        return vec![];
    };
    let candidates = plan(albums, enabled, known);
    let proofs = collect(candidates.iter().map(|&pair| async move {
        tokio::time::timeout_at(deadline, observed(catalog, cache, pair))
            .await
            .ok()
            .flatten()
            .map(|(x, y)| (pair, x, y))
    }))
    .await;
    let proofs: Vec<_> = proofs.into_iter().flatten().collect();
    // Limit both pair count and the number of complete track rows sent in a
    // single request. A single large soundtrack remains eligible.
    let mut rows = 0usize;
    let review: Vec<_> = proofs
        .iter()
        .take(BATCH_LIMIT)
        .take_while(|(_, x, _)| {
            rows += x.tracks.len();
            rows <= 220 || rows == x.tracks.len()
        })
        .map(|((a, b, _, _), x, y)| (*a, *b, x, y))
        .collect();
    let Some(yes) = crate::ai::decisions::album_page(&catalog.database, &settings, &review).await
    else {
        return vec![];
    };
    let accepted: Vec<_> = yes.into_iter().map(|i| proofs[i].0).collect();
    // A model may incorrectly vote for two competing editions from the same
    // source. Do not choose the first; leave both for a later/manual decision.
    let mut counts = BTreeMap::new();
    for (a, b, sa, sb) in &accepted {
        *counts.entry((&a.id, *sb)).or_insert(0usize) += 1;
        *counts.entry((&b.id, *sa)).or_insert(0usize) += 1;
    }
    accepted
        .into_iter()
        .filter(|(a, b, sa, sb)| counts[&(&a.id, *sb)] == 1 && counts[&(&b.id, *sa)] == 1)
        .map(|(a, b, _, _)| (a.id.clone(), b.id.clone()))
        .collect()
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
