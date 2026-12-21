//! Extra evidence only for release comparisons that were inconclusive.
use super::*;
use crate::catalog::metadata_api::discovery::artist_groups::recording_evidence::{
    self, Recording, LIMIT,
};
use crate::metadata::deezer::{DiscoveryQuery, DiscoveryTrack};
use meowwave_native_music::discovery_id::Entity;

const HYDRATION_LIMIT: usize = 4;

fn source(id: &str) -> Option<SourceId> {
    use meowwave_native_music::discovery_id::ScopedProvider;
    match Entity::Track.scoped(id) {
        Some(ScopedProvider::Monochrome) => Some(SourceId::Monochrome),
        Some(ScopedProvider::Netease) => Some(SourceId::Netease),
        Some(ScopedProvider::Bandcamp) => Some(SourceId::Bandcamp),
        _ if Entity::Track.valid(id) && id.bytes().all(|b| b.is_ascii_digit()) => {
            Some(SourceId::Deezer)
        }
        _ => None,
    }
}

fn push_tracks(target: &mut Vec<Recording>, rows: impl IntoIterator<Item = DiscoveryTrack>) {
    for track in rows {
        if target.len() == LIMIT {
            break;
        }
        if !target.iter().any(|existing| existing.track.id == track.id) {
            target.push(Recording { track, isrc: None });
        }
    }
}

fn same_recording_label(a: &DiscoveryTrack, b: &DiscoveryTrack) -> bool {
    a.duration_ms > 0
        && b.duration_ms > 0
        && a.duration_ms.abs_diff(b.duration_ms) <= 2500
        && artist_evidence::version_label(&a.title) == artist_evidence::version_label(&b.title)
}

impl RequestCache {
    async fn recording_sample(
        &self,
        provider: Provider<'_>,
        artist: &DiscoveryArtist,
    ) -> Result<Arc<[Recording]>, MetadataError> {
        cached(&self.artist_recordings, artist.id.clone(), async {
            let mut tracks = Vec::new();
            let artist_source = groups::artist_source(&artist.id);
            push_tracks(
                &mut tracks,
                self.seeds
                    .iter()
                    .filter(|track| {
                        source(&track.id) == artist_source
                            && recording_evidence::credited(track, artist)
                    })
                    .cloned(),
            );
            if tracks.len() < LIMIT {
                let _slot = self
                    .network
                    .acquire()
                    .await
                    .map_err(|_| MetadataError::Busy)?;
                let request = DiscoveryQuery {
                    q: None,
                    scope: Scope::Artist,
                    id: Some(artist.id.clone()),
                    offset: 0,
                };
                let result = match provider {
                    Provider::Deezer(deezer) => deezer.discover(request).await,
                    Provider::Monochrome(monochrome) => monochrome.discover(&request).await,
                    Provider::Netease(netease) => netease.discover(&request).await,
                    Provider::Bandcamp(bandcamp) => {
                        bandcamp
                            .discover_with_budget(&request, Duration::from_secs(4))
                            .await
                    }
                };
                match result {
                    Ok(page) => push_tracks(
                        &mut tracks,
                        page.tracks.into_iter().filter(|track| {
                            source(&track.id) == artist_source
                                && recording_evidence::credited(track, artist)
                        }),
                    ),
                    Err(error) if tracks.is_empty() => return Err(error),
                    Err(_) => {}
                }
            }
            Ok(tracks.into())
        })
        .await
    }

    async fn corroborate(
        &self,
        provider: Provider<'_>,
        row: &mut Recording,
    ) -> Result<(), MetadataError> {
        let _slot = self
            .network
            .acquire()
            .await
            .map_err(|_| MetadataError::Busy)?;
        let value = cached(&self.recording_details, row.track.id.clone(), async {
            match provider {
                Provider::Deezer(deezer) => {
                    let (track, isrc) = deezer.credited_recording_evidence(&row.track.id).await?;
                    Ok(Some(Recording { track, isrc }))
                }
                Provider::Monochrome(monochrome) => {
                    let isrc = monochrome.cached_recording_isrc(&row.track.id).await?;
                    Ok(Some(Recording {
                        track: row.track.clone(),
                        isrc,
                    }))
                }
                Provider::Bandcamp(_) | Provider::Netease(_) => Ok(None),
            }
        })
        .await?;
        if let Some(value) = value.filter(|value| same_recording_label(&row.track, &value.track)) {
            *row = value;
        }
        Ok(())
    }

    pub(super) async fn compare_provider_codes(
        &self,
        catalog: &Catalog,
        a: &DiscoveryArtist,
        b: &DiscoveryArtist,
    ) -> Result<Option<Proof>, MetadataError> {
        let (deezer, monochrome, left, right) = match (
            Provider::for_artist(catalog, a),
            Provider::for_artist(catalog, b),
        ) {
            (Some(Provider::Deezer(d)), Some(Provider::Monochrome(m))) => (d, m, a, b),
            (Some(Provider::Monochrome(m)), Some(Provider::Deezer(d))) => (d, m, b, a),
            _ => return Ok(None),
        };
        let discography = self.discography(Provider::Deezer(deezer), left).await?;
        let mut titles = Vec::new();
        let mut seen = std::collections::HashSet::new();
        // Sparse Deezer profiles can have no top tracks at all. A catalog
        // search for a few observed release names can find matching singles;
        // artist ID, exact codes and credits still have to agree on both sides.
        let mono_seeds = || {
            self.seeds.iter().filter(|track| {
                groups::artist_source(&track.artist.id) == Some(SourceId::Monochrome)
                    && recording_evidence::credited(track, right)
            })
        };
        let overlapping = mono_seeds().filter(|track| {
            self.seeds.iter().any(|peer| {
                source(&peer.id) == Some(SourceId::Deezer) && same_recording_label(peer, track)
            })
        });
        for title in overlapping
            .map(|track| &track.title)
            .chain(discography.albums.iter().take(2).map(|album| &album.title))
            .chain(mono_seeds().map(|track| &track.title))
        {
            let key = artist_evidence::version_label(title);
            if !key.is_empty() && seen.insert(key) {
                titles.push(title.as_str());
            }
            if titles.len() == 4 {
                break;
            }
        }
        // Some release endpoints omit every ISRC even for the same
        // barcode. Probe a small number of already observed album tracks;
        // their codes are validated again through Deezer and never deduced.
        let mut release_tracks = Vec::new();
        if let Ok(peer_discography) = self
            .discography(Provider::Monochrome(monochrome), right)
            .await
        {
            let edition_matches = candidates(&discography.albums, &peer_discography.albums, 2);
            for (_, peer_id) in edition_matches {
                if let Some(edition) = peer_discography.evidence.get(peer_id) {
                    for track in edition.tracks.iter().take(3) {
                        if seen.insert(artist_evidence::version_label(&track.title)) {
                            release_tracks.push(track.title.clone());
                        }
                    }
                }
                if release_tracks.len() >= 3 {
                    break;
                }
            }
        }
        let mut pairs = 0;
        let mut searched = std::collections::HashSet::new();
        // Prefer observed rendered search rows and explicit credit titles.
        // The artist's top tracks can be limited to two or unrelated reissues.
        for (query, exact_title) in titles
            .into_iter()
            .map(|title| (Some(title), true))
            .chain([(None, false)])
            .chain(
                release_tracks
                    .iter()
                    .take(3)
                    .map(|title| (Some(title.as_str()), true)),
            )
            .chain([(Some(right.name.as_str()), false)])
        {
            let _slot = self
                .network
                .acquire()
                .await
                .map_err(|_| MetadataError::Busy)?;
            let Ok(codes) = monochrome.credited_codes(right, query, exact_title).await else {
                continue;
            };
            for (candidate, code) in codes {
                if searched.len() >= 6 {
                    break;
                }
                if !searched.insert(code.clone()) {
                    continue;
                }
                let looked_up = cached(
                    &self.recording_details,
                    format!("deezer:isrc:{code}"),
                    async {
                        let track = deezer.recording_by_isrc(&code).await?;
                        Ok(Some(Recording {
                            track,
                            isrc: Some(code.clone()),
                        }))
                    },
                )
                .await;
                let Ok(Some(x)) = looked_up else {
                    continue;
                };
                let y = Recording {
                    track: candidate,
                    isrc: Some(code),
                };
                if recording_evidence::exact_pair(left, right, &x, &y) {
                    pairs += 1;
                }
                if pairs >= 2 {
                    return Ok(Some(Proof {
                        method: artist_evidence::Evidence::RecordingCredits {
                            recordings: 2,
                            isrc: true,
                        },
                        support: Support::StandardIdentifiers,
                        editions: Vec::new(),
                    }));
                }
            }
        }
        Ok(None)
    }

    pub(super) async fn compare_recordings(
        &self,
        catalog: &Catalog,
        left: &DiscoveryArtist,
        right: &DiscoveryArtist,
    ) -> Result<Option<Proof>, MetadataError> {
        let a = Provider::for_artist(catalog, left).ok_or(MetadataError::Unavailable)?;
        let b = Provider::for_artist(catalog, right).ok_or(MetadataError::Unavailable)?;
        let (lx, rx) = tokio::join!(
            self.recording_sample(a, left),
            self.recording_sample(b, right)
        );
        let (mut x, mut y) = (lx?.to_vec(), rx?.to_vec());
        // Search projections for Deezer sometimes omit all guest credits.
        // Only consider an uncredited hit for exact hydration when its title
        // and duration independently agree with a recording that credits the peer.
        let expand =
            |target: &mut Vec<Recording>, peer: &[Recording], owner: &DiscoveryArtist, provider| {
                if matches!(provider, Provider::Deezer(_)) {
                    push_tracks(
                        target,
                        self.seeds
                            .iter()
                            .filter(|track| {
                                source(&track.id) == groups::artist_source(&owner.id)
                                    && peer
                                        .iter()
                                        .any(|row| same_recording_label(track, &row.track))
                            })
                            .take(HYDRATION_LIMIT)
                            .cloned(),
                    );
                }
            };
        expand(&mut x, &y, left, a);
        expand(&mut y, &x, right, b);
        let context = |a: &[Recording]| a.iter().map(|r| r.track.clone()).collect::<Vec<_>>();
        let (xx, yy) = (context(&x), context(&y));
        let mut unavailable = false;
        for (rows, peer, provider) in [(&mut x, &yy, a), (&mut y, &xx, b)] {
            if !matches!(provider, Provider::Deezer(_) | Provider::Monochrome(_)) {
                continue;
            }
            for row in rows
                .iter_mut()
                .filter(|row| {
                    peer.iter()
                        .any(|other| same_recording_label(&row.track, other))
                })
                .take(HYDRATION_LIMIT)
            {
                unavailable |= self.corroborate(provider, row).await.is_err();
            }
        }

        let (recordings, strong) = match recording_evidence::compare(left, right, &x, &y) {
            recording_evidence::Match::Credits { recordings } if !unavailable => {
                (recordings, false)
            }
            recording_evidence::Match::Identifiers { recordings } => (recordings, true),
            recording_evidence::Match::Conflict => {
                if crate::metadata::debug_enabled() {
                    eprintln!("Artist identity: overlapping recordings have contradictory ISRCs");
                }
                return Ok(None);
            }
            _ if unavailable => return Err(MetadataError::Unavailable),
            _ => return Ok(None),
        };
        if crate::metadata::debug_enabled() {
            eprintln!(
                "Artist identity: corroborated recording credits ({recordings}, ISRC={strong})"
            );
        }
        Ok(Some(Proof {
            method: artist_evidence::Evidence::RecordingCredits {
                recordings,
                isrc: strong,
            },
            support: if strong {
                Support::StandardIdentifiers
            } else {
                Support::RecordingCredits
            },
            editions: Vec::new(),
        }))
    }
}
