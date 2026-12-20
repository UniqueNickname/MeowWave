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
