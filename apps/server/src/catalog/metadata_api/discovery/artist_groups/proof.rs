use std::{
    collections::HashMap,
    future::{poll_fn, Future},
    sync::Arc,
    task::Poll,
};

use tokio::sync::{Mutex, OnceCell, Semaphore};

use super::recording_evidence::Recording;
use super::*;
use crate::metadata::deezer::DiscoveryTrack;
mod bilingual;
mod recordings;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Support {
    RecordingCredits,
    ShortReleases,
    FullAlbum,
    IndependentFullAlbums,
    StandardIdentifiers,
}

impl Support {
    pub(super) fn provider_slot_priority(self) -> Self {
        match self {
            Self::IndependentFullAlbums => Self::FullAlbum,
            existing => existing,
        }
    }
}

pub(super) struct Proof {
    pub(super) method: artist_evidence::Evidence,
    pub(super) support: Support,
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
        comparison_alias: Option<&str>,
        admit_release_credit: bool,
        max_tracks: usize,
    ) -> Result<Option<artist_evidence::Release>, MetadataError> {
        match self {
            Self::Deezer(client) => {
                client
                    .artist_release_evidence(id, artist, admit_release_credit, max_tracks)
                    .await
            }
            Self::Monochrome(client) => {
                client
                    .artist_release_evidence(id, artist, admit_release_credit, max_tracks)
                    .await
            }
            Self::Netease(client) => {
                client
                    .artist_release_evidence(
                        id,
                        artist,
                        comparison_alias,
                        admit_release_credit,
                        max_tracks,
                    )
                    .await
            }
            Self::Bandcamp(client) => client.artist_release_evidence(id, artist).await,
        }
    }
}

struct Discography {
    albums: Arc<[DiscoveryAlbum]>,
    evidence: BTreeMap<String, artist_evidence::Release>,
}

type Cached<T> = Arc<OnceCell<Result<T, ()>>>;
type ReleaseKey = (String, String, bool);

pub(in crate::catalog::metadata_api::discovery) struct RequestCache {
    seeds: Vec<DiscoveryTrack>,
    artist_recordings: Mutex<HashMap<String, Cached<Arc<[Recording]>>>>,
    recording_details: Mutex<HashMap<String, Cached<Option<Recording>>>>,
    discographies: Mutex<HashMap<String, Cached<Arc<Discography>>>>,
    releases: Mutex<HashMap<ReleaseKey, Cached<Option<artist_evidence::Release>>>>,
    network: Semaphore,
    card_provider_slots: Option<[Semaphore; 4]>,
    comparison_aliases: BTreeMap<String, String>,
}

impl Default for RequestCache {
    fn default() -> Self {
        Self {
            seeds: Vec::new(),
            artist_recordings: Mutex::default(),
            recording_details: Mutex::default(),
            discographies: Mutex::default(),
            releases: Mutex::default(),
            network: Semaphore::new(4),
            card_provider_slots: None,
            comparison_aliases: BTreeMap::new(),
        }
    }
}

async fn cached<K: Eq + std::hash::Hash, T: Clone>(
    entries: &Mutex<HashMap<K, Cached<T>>>,
    key: K,
    load: impl Future<Output = Result<T, MetadataError>>,
) -> Result<T, MetadataError> {
    let cell = Arc::clone(entries.lock().await.entry(key).or_default());
    cell.get_or_init(|| async { load.await.map_err(|_| ()) })
        .await
        .clone()
        .map_err(|_| MetadataError::Unavailable)
}

// All callers provide a small, bounded set; work remains in the request,
// so cancellation drops pending futures and releases admission permits.
pub(in crate::catalog::metadata_api::discovery) async fn collect<F: Future>(
    futures: impl IntoIterator<Item = F>,
) -> Vec<F::Output> {
    let mut pending: Vec<_> = futures
        .into_iter()
        .map(|future| (Box::pin(future), None))
        .collect();
    poll_fn(|cx| {
        let mut ready = true;
        for (future, result) in &mut pending {
            if result.is_some() {
                continue;
            }
            match future.as_mut().poll(cx) {
                Poll::Ready(value) => *result = Some(value),
                Poll::Pending => ready = false,
            }
        }
        if ready {
            Poll::Ready(
                pending
                    .iter_mut()
                    .filter_map(|(_, result)| result.take())
                    .collect(),
            )
        } else {
            Poll::Pending
        }
    })
    .await
}

impl RequestCache {
    pub(in crate::catalog::metadata_api::discovery) fn for_release_cards() -> Self {
        Self {
            network: Semaphore::new(8),
            card_provider_slots: Some(std::array::from_fn(|_| Semaphore::new(2))),
            ..Self::default()
        }
    }

    pub(super) fn for_cohort(
        cohort: &Cohort<'_>,
        aliases: &Aliases,
        seeds: &[DiscoveryTrack],
    ) -> Self {
        let comparison_aliases = cohort
            .profiles
            .iter()
            .filter_map(|artist| {
                let alias = aliases
                    .get(&artist.id)?
                    .iter()
                    .find(|alias| candidate_key(alias) == cohort.key)?;
                (candidate_key(&artist.name) != cohort.key)
                    .then(|| (artist.id.clone(), alias.clone()))
            })
            .collect();
        Self {
            seeds: seeds.iter().take(120).cloned().collect(),
            comparison_aliases,
            ..Self::default()
        }
    }

    async fn discography(
        &self,
        provider: Provider<'_>,
        artist: &DiscoveryArtist,
    ) -> Result<Arc<Discography>, MetadataError> {
        cached(&self.discographies, artist.id.clone(), async {
            let _slot = self
                .network
                .acquire()
                .await
                .map_err(|_| MetadataError::Busy)?;
            provider.discography(artist).await.map(Arc::new)
        })
        .await
    }

    async fn evidence(
        &self,
        provider: Provider<'_>,
        artist: &DiscoveryArtist,
        discography: &Discography,
        release: &str,
        admit_release_credit: bool,
    ) -> Result<Option<artist_evidence::Release>, MetadataError> {
        if let Some(saved) = discography.evidence.get(release) {
            return Ok(Some(saved.clone()));
        }
        cached(
            &self.releases,
            (artist.id.clone(), release.to_owned(), admit_release_credit),
            async {
                // Pipeline across sources, not within one provider's own
                // small admission gate. A swarm of same-source requests
                // otherwise fails Busy before older cards get compared.
                let _provider_slot = match &self.card_provider_slots {
                    Some(slots) => {
                        let index = match provider {
                            Provider::Deezer(_) => 0,
                            Provider::Monochrome(_) => 1,
                            Provider::Netease(_) => 2,
                            Provider::Bandcamp(_) => 3,
                        };
                        Some(
                            slots[index]
                                .acquire()
                                .await
                                .map_err(|_| MetadataError::Busy)?,
                        )
                    }
                    None => None,
                };
                let _slot = self
                    .network
                    .acquire()
                    .await
                    .map_err(|_| MetadataError::Busy)?;
                provider
                    .evidence(
                        release,
                        artist,
                        self.comparison_aliases.get(&artist.id).map(String::as_str),
                        admit_release_credit,
                        self.card_provider_slots
                            .as_ref()
                            .map_or(100, |_| artist_evidence::search_cards::MAX_TRACKS),
                    )
                    .await
            },
        )
        .await
    }

    pub(in crate::catalog::metadata_api::discovery) async fn observed_release(
        &self,
        catalog: &Catalog,
        artist: &DiscoveryArtist,
        release: &str,
    ) -> Option<artist_evidence::Release> {
        self.observed_card(catalog, artist, release, false).await
    }

    pub(in crate::catalog::metadata_api::discovery) async fn credited_release(
        &self,
        catalog: &Catalog,
        artist_id: &str,
        release: &str,
    ) -> Option<artist_evidence::Release> {
        let artist = DiscoveryArtist {
            id: artist_id.into(),
            name: String::new(),
            artwork: None,
            release_count: None,
        };
        self.observed_card(catalog, &artist, release, true).await
    }

    async fn observed_card(
        &self,
        catalog: &Catalog,
        artist: &DiscoveryArtist,
        release: &str,
        admit_release_credit: bool,
    ) -> Option<artist_evidence::Release> {
        let provider = Provider::for_artist(catalog, artist)?;
        self.evidence(
            provider,
            artist,
            &Discography {
                albums: Arc::from([]),
                evidence: BTreeMap::new(),
            },
            release,
            admit_release_credit,
        )
        .await
        .ok()
        .flatten()
    }

    pub(super) async fn compare(
        &self,
        catalog: &Catalog,
        a: &DiscoveryArtist,
        b: &DiscoveryArtist,
    ) -> Result<Option<Proof>, MetadataError> {
        let release = self.compare_releases(catalog, a, b).await;
        if matches!(release, Ok(Some(_))) {
            return release;
        }
        if let Ok(Ok(Some(proof))) = tokio::time::timeout(
            Duration::from_secs(5),
            self.compare_provider_codes(catalog, a, b),
        )
        .await
        {
            return Ok(Some(proof));
        }
        match tokio::time::timeout(
            Duration::from_secs(4),
            self.compare_recordings(catalog, a, b),
        )
        .await
        {
            Ok(Ok(Some(proof))) => Ok(Some(proof)),
            // Do not change a completed negative release comparison into
            // uncertainty because a bounded optional probe timed out.
            _ => release,
        }
    }

    async fn compare_releases(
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
        failure.map_or(Ok(None), Err)
    }
}
