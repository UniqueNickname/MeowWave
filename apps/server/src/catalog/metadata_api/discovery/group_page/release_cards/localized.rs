use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::{
    artist_evidence::localized::{assess, Confirmation},
    artwork::discovery::release_cover,
};

type Candidate<'a> = (&'a DiscoveryAlbum, SourceId);

fn plan<'a>(
    albums: &'a [(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
) -> Vec<(Candidate<'a>, Candidate<'a>)> {
    let mut days = BTreeMap::<_, BTreeMap<SourceId, Vec<(&DiscoveryAlbum, String)>>>::new();
    for (album, primary) in albums {
        let Some(source) =
            groups::artist_source(primary).filter(|_| enabled.contains(primary.as_str()))
        else {
            continue;
        };
        if let Some((label, day, _)) = key(album, primary) {
            let bucket = days.entry(day).or_default().entry(source).or_default();
            if !bucket.iter().any(|(other, _)| other.id == album.id) {
                bucket.push((album, label));
            }
        }
    }
    let mut pairs = Vec::new();
    for sources in days.values().rev() {
        let exact: Vec<_> = sources
            .iter()
            .filter_map(|(&source, choices)| {
                let [(album, label)] = choices.as_slice() else {
                    return None;
                };
                Some((*album, source, label))
            })
            .collect();
        for (index, (a, sa, la)) in exact.iter().enumerate() {
            for (b, sb, lb) in &exact[index + 1..] {
                let known_pair = known
                    .get(&a.id)
                    .zip(known.get(&b.id))
                    .is_some_and(|(x, y)| x == y);
                if la != lb && !known_pair {
                    pairs.push(((*a, *sa), (*b, *sb)));
                }
            }
        }
    }
    pairs
}

pub(super) async fn verify(
    catalog: &Catalog,
    albums: &[(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    cache: &RequestCache,
    deadline: tokio::time::Instant,
) -> Vec<(String, String)> {
    collect(plan(albums, enabled, known).into_iter().take(12).map(
        |((a, sa), (b, sb))| async move {
            tokio::time::timeout_at(deadline, async {
                let covers = async {
                    tokio::join!(
                        async { release_cover::read(catalog, sa, a.artwork.as_deref()?).await },
                        async { release_cover::read(catalog, sb, b.artwork.as_deref()?).await },
                    )
                };
                let tracks = async {
                    Some(tokio::join!(
                        cache.observed_release(catalog, a.artist.as_ref()?, &a.id),
                        cache.observed_release(catalog, b.artist.as_ref()?, &b.id),
                    ))
                };
                let ((left, right), observed) = tokio::join!(covers, tracks);
                let (x, y) = observed?;
                let matches = match assess(&x?, &y?)? {
                    Confirmation::Barcode => true,
                    Confirmation::CoverRequired => {
                        left.zip(right).is_some_and(|(x, y)| x.matches(&y))
                    }
                };
                matches.then(|| (a.id.clone(), b.id.clone()))
            })
            .await
            .ok()
            .flatten()
        },
    ))
    .await
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::DiscoveryArtist;
    fn r(id: &str, owner: &str, title: &str, kind: &str, day: &str) -> (DiscoveryAlbum, String) {
        (
            DiscoveryAlbum {
                id: id.into(),
                title: title.into(),
                release_type: Some(kind.into()),
                artist: Some(DiscoveryArtist {
                    id: owner.into(),
                    name: "Artist".into(),
                    artwork: None,
                    release_count: None,
                }),
                artwork: None,
                release_date: Some(day.into()),
            },
            owner.into(),
        )
    }

    #[test]
    fn translated_candidates_are_scoped_to_exact_day_and_one_release_per_source() {
        let enabled = HashSet::from(["11", "ne-b-22", "mc-b-33"]);
        let rows = vec![
            r("101", "11", "Midnight Parade", "single", "2026-02-04"),
            r(
                "ne-a-21",
                "ne-b-22",
                "ヨフケノパレエド",
                "single",
                "2026-02-04",
            ),
            r(
                "mc-a-31",
                "mc-b-33",
                "ヨフケノパレエド",
                "single",
                "2026-02-05",
            ),
        ];
        assert_eq!(plan(&rows, &enabled, &BTreeMap::new()).len(), 1);
        let mut ambiguous = rows;
        ambiguous.push(r(
            "ne-a-22",
            "ne-b-22",
            "Separate single",
            "single",
            "2026-02-04",
        ));
        assert!(plan(&ambiguous, &enabled, &BTreeMap::new()).is_empty());
    }
}
