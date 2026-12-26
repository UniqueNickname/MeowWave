use super::*;
use crate::catalog::artist_evidence::{search_cards, Release};

fn corroborates(left: &Release, right: &Release) -> bool {
    matches!(left.kind.as_str(), "album" | "ep")
        && matches!(right.kind.as_str(), "album" | "ep")
        && left.tracks.len() >= 5
        && search_cards::compare(left, right) == Some(search_cards::Match::Confirmed)
}

type ObservedPair<'a> = (
    &'a Release,
    &'a Release,
    &'a DiscoveryAlbum,
    &'a DiscoveryAlbum,
);

async fn confirm<'a>(
    catalog: &Catalog,
    a: &DiscoveryArtist,
    b: &DiscoveryArtist,
    pairs: Vec<ObservedPair<'a>>,
) -> Option<(String, String)> {
    let settings = catalog.ai_settings().await?;
    if crate::metadata::debug_enabled() {
        eprintln!(
            "ai artist-identity: profiles={}/{} hydrated_pairs={}",
            a.id,
            b.id,
            pairs.len()
        );
    }
    for (x, y, card_a, card_b) in pairs {
        let translated = matches!(x.kind.as_str(), "album" | "ep")
            && matches!(y.kind.as_str(), "album" | "ep")
            && search_cards::compare(x, y) == Some(search_cards::Match::TranslationReview);
        if !corroborates(x, y) {
            if !translated {
                continue;
            }
            // A translated album alone needs an independently matching cover.
            let (Some(sa), Some(sb), Some(art_a), Some(art_b)) = (
                groups::artist_source(&a.id),
                groups::artist_source(&b.id),
                card_a.artwork.as_deref(),
                card_b.artwork.as_deref(),
            ) else {
                continue;
            };
            use crate::catalog::artwork::discovery::release_cover;
            let (pa, pb) = tokio::join!(
                release_cover::read(catalog, sa, art_a),
                release_cover::read(catalog, sb, art_b)
            );
            if !pa.zip(pb).is_some_and(|(a, b)| a.matches(&b)) {
                continue;
            }
        }
        return (crate::ai::decisions::artist(&catalog.database, &settings, a, x, b, y).await
            == Some(true))
        .then(|| (card_a.id.clone(), card_b.id.clone()));
    }
    if crate::metadata::debug_enabled() {
        eprintln!(
            "ai artist-identity: profiles={}/{} no_eligible_album",
            a.id, b.id
        );
    }
    None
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
                        self.evidence(left, a, lx, x, true, false),
                        self.evidence(right, b, rx, y, true, false)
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
            .zip(corresponding.iter().copied())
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
        // An unavailable unrelated release cannot erase positive, independently
        // verified evidence. Rival profiles are still reconciled separately.
        let observed = left_evidence
            .iter()
            .zip(&right_evidence)
            .zip(corresponding)
            .filter_map(|((left, right), (x, y))| {
                let card_a = lx.albums.iter().find(|album| album.id == x)?;
                let card_b = rx.albums.iter().find(|album| album.id == y)?;
                Some((left, right, card_a, card_b))
            })
            .collect();
        if let Some(pair) = Box::pin(confirm(catalog, a, b, observed)).await {
            if !editions.contains(&pair) {
                editions.push(pair);
            }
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
    right.kind = "ep".into();
    assert!(corroborates(&left, &right));
    right.title = "Original: Soundtrack".into();
    assert!(corroborates(&left, &right));
    right.tracks[1].duration_ms += 5000;
    assert!(!corroborates(&left, &right));
    right = left.clone();
    right.tracks.pop();
    assert!(!corroborates(&right, &right));
}
