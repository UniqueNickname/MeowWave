use super::*;
use crate::catalog::artist_evidence::bilingual_profile;

impl RequestCache {
    // A short, request-scoped supplement to the ordinary release proof.
    // This only pairs already observed release IDs; no extra catalog scan.
    pub(super) async fn bilingual_proof(
        &self,
        sides: [(Provider<'_>, &DiscoveryArtist, &Discography); 2],
    ) -> Option<Proof> {
        let [(left, a, lx), (right, b, rx)] = sides;
        if !matches!(left, Provider::Netease(_)) && !matches!(right, Provider::Netease(_)) {
            return None;
        }
        let eligible = |a: &DiscoveryAlbum, b: &DiscoveryAlbum| {
            a.release_type == b.release_type
                && matches!(a.release_type.as_deref(), Some("album" | "ep"))
                && bilingual_profile::titles(&a.title, &b.title)
        };
        let choices = lx
            .albums
            .iter()
            .filter_map(|left| {
                let mut rights = rx.albums.iter().filter(|right| eligible(left, right));
                let right = rights.next()?;
                if rights.next().is_some()
                    || lx
                        .albums
                        .iter()
                        .filter(|peer| eligible(peer, right))
                        .count()
                        != 1
                {
                    return None;
                }
                Some((left.id.as_str(), right.id.as_str()))
            })
            .take(4)
            .collect::<Vec<_>>();
        let mut evidence = Vec::<std::collections::BTreeSet<String>>::new();
        for batch in choices.chunks(2) {
            let results = collect(batch.iter().map(|&(x, y)| async move {
                tokio::join!(
                    self.evidence(left, a, lx, x, false, false),
                    self.evidence(right, b, rx, y, false, false)
                )
            }))
            .await;
            for (x, y) in results {
                let (Ok(Some(x)), Ok(Some(y))) = (x, y) else {
                    continue;
                };
                let Some(titles) = bilingual_profile::recordings(&x, &y) else {
                    continue;
                };
                if evidence.iter().any(|old| old.is_disjoint(&titles)) {
                    return Some(Proof {
                        method: artist_evidence::Evidence::ParallelEditions,
                        support: Support::FullAlbum,
                        editions: Vec::new(),
                    });
                }
                evidence.push(titles);
            }
        }
        None
    }
}
