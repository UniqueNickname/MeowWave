use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::{
    artist_evidence::localized::{assess, Confirmation},
    artwork::discovery::release_cover,
};

#[derive(Clone, Copy)]
struct Candidate<'a> {
    album: &'a DiscoveryAlbum,
    source: SourceId,
    profile: &'a str,
}

impl Candidate<'_> {
    fn primary(self) -> bool {
        self.album
            .artist
            .as_ref()
            .is_some_and(|artist| artist.id == self.profile)
    }
}
type Pair<'a> = (Candidate<'a>, Candidate<'a>);
const LOCALIZED_LIMIT: usize = 32;
const REGIONAL_LIMIT: usize = 8;

fn confirmed(a: &DiscoveryAlbum, b: &DiscoveryAlbum, known: &BTreeMap<String, String>) -> bool {
    known
        .get(&a.id)
        .zip(known.get(&b.id))
        .is_some_and(|(x, y)| x == y)
}

fn regional<'a>(
    albums: &'a [(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
) -> Vec<Pair<'a>> {
    let mut labels = BTreeMap::<_, BTreeMap<SourceId, Vec<(Candidate<'a>, time::Date)>>>::new();
    for (album, primary) in albums {
        let Some(source) =
            groups::artist_source(primary).filter(|_| enabled.contains(primary.as_str()))
        else {
            continue;
        };
        if let Some((label, day, kind)) = display_key(album) {
            let bucket = labels
                .entry((label, kind))
                .or_default()
                .entry(source)
                .or_default();
            if !bucket.iter().any(|(other, _)| other.album.id == album.id) {
                bucket.push((
                    Candidate {
                        album,
                        source,
                        profile: primary,
                    },
                    day,
                ));
            }
        }
    }
    let mut pairs = Vec::new();
    for sources in labels.values() {
        let unique: Vec<_> = sources
            .values()
            .filter_map(|rows| {
                let [row] = rows.as_slice() else { return None };
                Some(*row)
            })
            .collect();
        for (i, (a, da)) in unique.iter().enumerate() {
            for (b, db) in &unique[i + 1..] {
                let gap = (*da - *db).whole_days().abs();
                if (2..=31).contains(&gap) && !confirmed(a.album, b.album, known) {
                    pairs.push((gap, *a, *b));
                }
            }
        }
    }
    pairs.sort_by_key(|(gap, a, b)| (*gap, a.album.id.as_str(), b.album.id.as_str()));
    pairs
        .into_iter()
        .take(REGIONAL_LIMIT)
        .map(|(_, a, b)| (a, b))
        .collect()
}

fn plan<'a>(
    albums: &'a [(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
) -> Vec<Pair<'a>> {
    let mut days = BTreeMap::<_, BTreeMap<SourceId, Vec<(Candidate<'a>, String)>>>::new();
    for (album, primary) in albums {
        let Some(source) =
            groups::artist_source(primary).filter(|_| enabled.contains(primary.as_str()))
        else {
            continue;
        };
        if let Some((label, day, _)) = display_key(album) {
            let bucket = days.entry(day).or_default().entry(source).or_default();
            if !bucket.iter().any(|(other, _)| other.album.id == album.id) {
                bucket.push((
                    Candidate {
                        album,
                        source,
                        profile: primary,
                    },
                    label,
                ));
            }
        }
    }
    let mut pairs = Vec::new();
    for sources in days.values().rev() {
        let exact: Vec<_> = sources
            .values()
            .filter_map(|choices| {
                let [(candidate, label)] = choices.as_slice() else {
                    return None;
                };
                Some((*candidate, label))
            })
            .collect();
        for (index, (a, la)) in exact.iter().enumerate() {
            for (b, lb) in &exact[index + 1..] {
                if (la != lb || !a.primary() || !b.primary()) && !confirmed(a.album, b.album, known)
                {
                    pairs.push((*a, *b));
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
    // A separate quota prevents an active artist's new translated singles
    // from starving dated regional matches in the older discography.
    let candidates = regional(albums, enabled, known)
        .into_iter()
        .map(|p| (p, false))
        .chain(
            plan(albums, enabled, known)
                .into_iter()
                .take(LOCALIZED_LIMIT)
                .map(|p| (p, true)),
        );
    collect(candidates.map(|((a, b), need_art)| async move {
        tokio::time::timeout_at(deadline, async {
            let covers = async {
                if !need_art {
                    return (None, None);
                }
                tokio::join!(
                    async {
                        release_cover::read(catalog, a.source, a.album.artwork.as_deref()?).await
                    },
                    async {
                        release_cover::read(catalog, b.source, b.album.artwork.as_deref()?).await
                    },
                )
            };
            let tracks = async {
                tokio::join!(
                    cache.credited_release(catalog, a.profile, &a.album.id),
                    cache.credited_release(catalog, b.profile, &b.album.id),
                )
            };
            let ((left, right), (x, y)) = tokio::join!(covers, tracks);
            let matches = match assess(&x?, &y?)? {
                Confirmation::Barcode => true,
                Confirmation::CoverRequired => left.zip(right).is_some_and(|(x, y)| x.matches(&y)),
            };
            matches.then(|| (a.album.id.clone(), b.album.id.clone()))
        })
        .await
        .ok()
        .flatten()
    }))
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

    #[test]
    fn regional_and_collaborator_cards_are_nominated_for_strict_evidence() {
        let enabled = HashSet::from(["11", "mc-b-33", "ne-b-22"]);
        let rows = vec![
            r("101", "11", "Aimai", "single", "2025-01-22"),
            r("ne-a-21", "ne-b-22", "Aimai", "single", "2025-02-05"),
        ];
        assert_eq!(regional(&rows, &enabled, &BTreeMap::new()).len(), 1);
        assert!(plan(&rows, &enabled, &BTreeMap::new()).is_empty());

        let mut credited = r("ne-a-22", "ne-b-22", "Rendezvous", "single", "2024-09-25");
        credited.0.artist.as_mut().unwrap().id = "ne-b-99".into();
        let collaboration = vec![
            r("102", "11", "Rendezvous", "single", "2024-09-25"),
            credited,
        ];
        assert_eq!(plan(&collaboration, &enabled, &BTreeMap::new()).len(), 1);
    }
}
