use super::*;
use crate::catalog::artist_evidence::{search_cards, Release};

fn corroborates(left: &Release, right: &Release) -> bool {
    left.kind == "album"
        && right.kind == "album"
        && left.tracks.len() >= 5
        && artist_evidence::same_edition(left, right)
        && search_cards::compare(left, right) == Some(search_cards::Match::Confirmed)
}

async fn confirm(
    catalog: &Catalog,
    a: &DiscoveryArtist,
    b: &DiscoveryArtist,
    left: &[Release],
    right: &[Release],
) -> bool {
    let Some((x, y)) = left.iter().zip(right).find(|(x, y)| corroborates(x, y)) else {
        return false;
    };
    let Some(settings) = catalog.ai_settings().await else {
        return false;
    };
    crate::ai::decisions::artist(&catalog.database, &settings, a, x, b, y).await == Some(true)
}

impl RequestCache {
    pub(super) async fn compare_releases(
        &self,
        catalog: &Catalog,
        a: &DiscoveryArtist,
        b: &DiscoveryArtist,
    ) -> Result<Option<Proof>, MetadataError> {
        let left = Provider::for_artist(catalog, a).ok_or(MetadataError::Unavailable)?;
        let right = Provider::for_artist(catalog, b).ok_or(MetadataError::Unavailable)?;
        let (lx, rx) = tokio::join!(self.discography(left, a), self.discography(right, b));
        let (lx, rx) = (lx?, rx?);
        // Localized catalogs may give some releases different track titles.
        // Sample a few more independently named editions without weakening
        // the recording checks or increasing concurrency or the deadline.
        let limit = if self.comparison_aliases.contains_key(&a.id)
            || self.comparison_aliases.contains_key(&b.id)
        {
            ALIAS_RELEASE_LIMIT
        } else {
            RELEASE_LIMIT
        };
        let choices = candidates(&lx.albums, &rx.albums, limit);
        let mut editions = Vec::new();
        let mut corresponding = Vec::new();
        let mut left_evidence = Vec::new();
        let mut right_evidence = Vec::new();
        let mut failure = None;
        for batch in choices.chunks(2) {
            let observed = collect(batch.iter().map(|&(x, y)| {
                let (lx, rx) = (&lx, &rx);
                async move {
                    tokio::join!(
                        self.evidence(left, a, lx, x, true),
                        self.evidence(right, b, rx, y, true)
                    )
                }
            }))
            .await;
            for ((x, y), (dx, my)) in batch.iter().copied().zip(observed) {
                match (dx, my) {
                    (Ok(Some(dx)), Ok(Some(my))) => {
                        if artist_evidence::same_edition(&dx, &my) {
                            editions.push((x.to_owned(), y.to_owned()));
                        }
                        corresponding.push((x, y));
                        left_evidence.push(dx);
                        right_evidence.push(my);
                    }
                    (Err(error), _) | (_, Err(error)) => {
                        failure.get_or_insert(error);
                    }
                    _ => {}
                }
            }
            if let Some(method) = artist_evidence::compare(&left_evidence, &right_evidence) {
                let support = if method == artist_evidence::Evidence::StandardIdentifiers {
                    Support::StandardIdentifiers
                } else if artist_evidence::strength::independent_full_albums(
                    &left_evidence,
                    &right_evidence,
                ) {
                    Support::IndependentFullAlbums
                } else if artist_evidence::strength::has_full_album(&left_evidence, &right_evidence)
                {
                    Support::FullAlbum
                } else {
                    Support::ShortReleases
                };
                return Ok(Some(Proof {
                    method,
                    support,
                    editions,
                }));
            }
        }
        if let Some(proof) = self
            .bilingual_proof([(left, a, &lx), (right, b, &rx)])
            .await
        {
            return Ok(Some(proof));
        }
        // An album with a confirmed matching GTIN and complete track list
        // can prove identity if the exact recording identifiers corroborate it.
        let pair = left_evidence
            .iter_mut()
            .zip(&mut right_evidence)
            .zip(corresponding)
            .find_map(|((dx, my), (x, y))| match (left, right) {
                (Provider::Deezer(provider), _)
                    if artist_evidence::can_corroborate_isrc(dx, my) =>
                {
                    Some((provider, a, x, dx, my))
                }
                (_, Provider::Deezer(provider))
                    if artist_evidence::can_corroborate_isrc(my, dx) =>
                {
                    Some((provider, b, y, my, dx))
                }
                _ => None,
            });
        if let Some((provider, owner, id, album, other)) = pair {
            let _slot = self
                .network
                .acquire()
                .await
                .map_err(|_| MetadataError::Busy)?;
            if let Err(error) = provider
                .corroborate_artist_release(id, owner, album, other)
                .await
            {
                failure.get_or_insert(error);
            }
            if artist_evidence::exact_album_recording_ids(album, other) {
                return Ok(Some(Proof {
                    method: artist_evidence::Evidence::StandardIdentifiers,
                    support: Support::StandardIdentifiers,
                    editions,
                }));
            }
        }
        if failure.is_none() && confirm(catalog, a, b, &left_evidence, &right_evidence).await {
            return Ok(Some(Proof {
                method: artist_evidence::Evidence::AiJudged,
                support: Support::FullAlbum,
                editions,
            }));
        }
        failure.map_or(Ok(None), Err)
    }
}

#[test]
fn namesakes_need_their_own_matching_album_before_an_ai_vote() {
    let left = Release {
        title: "Original Soundtrack".into(),
        kind: "album".into(),
        date: Some("2025-04-15".into()),
        standard_id: None,
        tracks: (1..=5)
            .map(|n| artist_evidence::Track {
                title: format!("Theme {n}"),
                position: (1, n),
                duration_ms: 120000 + 1000 * u64::from(n),
                credits: vec!["RAM".into()],
                isrc: None,
            })
            .collect(),
    };
    let mut right = left.clone();
    assert!(corroborates(&left, &right));
    right.tracks[1].duration_ms += 5000;
    assert!(!corroborates(&left, &right));
    right = left.clone();
    right.tracks.pop();
    assert!(!corroborates(&right, &right));
}
