use std::{collections::HashMap, sync::Arc};

use super::*;

pub(super) struct Proof {
    pub(super) method: artist_evidence::Evidence,
    pub(super) editions: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
enum Provider<'a> {
    Deezer(&'a crate::metadata::deezer::Deezer),
    Monochrome(&'a crate::metadata::monochrome::Monochrome),
    Netease(&'a crate::metadata::netease::Netease),
    Bandcamp(&'a std::sync::Arc<crate::metadata::bandcamp::Bandcamp>),
}

impl<'a> Provider<'a> {
    fn for_artist(catalog: &'a Catalog, artist: &DiscoveryArtist) -> Option<Self> {
        match groups::artist_source(&artist.id)? {
            SourceId::Deezer => catalog.discovery.as_ref().map(Self::Deezer),
            SourceId::Monochrome => catalog.monochrome.as_ref().map(Self::Monochrome),
            SourceId::Netease => catalog.netease.as_deref().map(Self::Netease),
            SourceId::Bandcamp => catalog.bandcamp.as_ref().map(Self::Bandcamp),
            _ => None,
        }
    }

    async fn discography(self, artist: &DiscoveryArtist) -> Result<Discography, MetadataError> {
        let albums = match self {
            Self::Deezer(client) => client.recent_artist_releases(artist).await?,
            Self::Monochrome(client) => {
                let (albums, evidence) = client.artist_release_bundle(artist).await?;
                return Ok(Discography {
                    albums: albums.into(),
                    evidence,
                });
            }
            Self::Netease(client) => client.artist_release_candidates(artist).await?,
            Self::Bandcamp(client) => client.artist_release_candidates(artist).await?,
        };
        Ok(Discography {
            albums: albums.into(),
            evidence: BTreeMap::new(),
        })
    }

    async fn evidence(
        self,
        id: &str,
        artist: &DiscoveryArtist,
    ) -> Result<Option<artist_evidence::Release>, MetadataError> {
        match self {
            Self::Deezer(client) => client.artist_release_evidence(id, artist).await,
            Self::Monochrome(client) => client.artist_release_evidence(id, artist).await,
            Self::Netease(client) => client.artist_release_evidence(id, artist).await,
            Self::Bandcamp(client) => client.artist_release_evidence(id, artist).await,
        }
    }
}

struct Discography {
    albums: Arc<[DiscoveryAlbum]>,
    evidence: BTreeMap<String, artist_evidence::Release>,
}

#[derive(Default)]
pub(super) struct RequestCache {
    discographies: HashMap<String, Arc<[DiscoveryAlbum]>>,
    releases: HashMap<(String, String), Option<artist_evidence::Release>>,
}

impl RequestCache {
    async fn discography(
        &self,
        provider: Provider<'_>,
        artist: &DiscoveryArtist,
    ) -> Result<Discography, MetadataError> {
        match self.discographies.get(&artist.id) {
            Some(saved) => Ok(Discography {
                albums: Arc::clone(saved),
                evidence: BTreeMap::new(),
            }),
            None => provider.discography(artist).await,
        }
    }

    fn remember(&mut self, artist: &DiscoveryArtist, value: Discography) -> Arc<[DiscoveryAlbum]> {
        for (id, release) in value.evidence {
            self.releases.insert((artist.id.clone(), id), Some(release));
        }
        self.discographies
            .insert(artist.id.clone(), Arc::clone(&value.albums));
        value.albums
    }

    async fn evidence(
        &self,
        provider: Provider<'_>,
        key: &(String, String),
        artist: &DiscoveryArtist,
    ) -> Result<Option<artist_evidence::Release>, MetadataError> {
        match self.releases.get(key) {
            Some(saved) => Ok(saved.clone()),
            None => provider.evidence(&key.1, artist).await,
        }
    }

    pub(super) async fn compare(
        &mut self,
        catalog: &Catalog,
        a: &DiscoveryArtist,
        b: &DiscoveryArtist,
    ) -> Result<Option<Proof>, MetadataError> {
        let left = Provider::for_artist(catalog, a).ok_or(MetadataError::Unavailable)?;
        let right = Provider::for_artist(catalog, b).ok_or(MetadataError::Unavailable)?;
        let (lx, rx) = tokio::join!(self.discography(left, a), self.discography(right, b));
        let (lx, rx) = (lx?, rx?);
        let lx = self.remember(a, lx);
        let rx = self.remember(b, rx);
        let mut editions = Vec::new();
        let mut left_evidence = Vec::new();
        let mut right_evidence = Vec::new();
        let mut failure = None;
        for (x, y) in candidates(&lx, &rx) {
            let keys = ((a.id.clone(), x.to_owned()), (b.id.clone(), y.to_owned()));
            let (dx, my) = tokio::join!(
                self.evidence(left, &keys.0, a),
                self.evidence(right, &keys.1, b)
            );
            let (dx, my) = match (dx, my) {
                (Ok(dx), Ok(my)) => (dx, my),
                (Err(error), _) | (_, Err(error)) => {
                    failure.get_or_insert(error);
                    continue;
                }
            };
            self.releases.insert(keys.0, dx.clone());
            self.releases.insert(keys.1, my.clone());
            if let (Some(dx), Some(my)) = (dx, my) {
                if artist_evidence::same_edition(&dx, &my) {
                    editions.push((x.to_owned(), y.to_owned()));
                }
                left_evidence.push(dx);
                right_evidence.push(my);
            }
            if let Some(method) = artist_evidence::compare(&left_evidence, &right_evidence) {
                return Ok(Some(Proof { method, editions }));
            }
        }
        failure.map_or(Ok(None), Err)
    }
}
