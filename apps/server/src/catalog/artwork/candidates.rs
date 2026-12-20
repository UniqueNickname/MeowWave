//! Candidates from verified release links only; never match by artist/title.
use meowwave_native_music::provider_registry::central::{
    SourceId, SourceOperation, SourceSnapshot,
};
use meowwave_native_music::{discovery_id::Entity as DiscoveryEntity, netease_artwork::cover_url};
use reqwest::Url;
use uuid::Uuid;

use super::{Catalog, Image};
use crate::{
    auth::AuthFailure,
    metadata::identity::{Entity, ExternalKey},
};

#[derive(sqlx::FromRow)]
pub(in crate::catalog) struct ReleaseEvidence {
    pub(super) release_mbid: Option<String>,
    pub(super) group_mbid: Option<String>,
    pub(super) deezer_id: Option<String>,
    pub(super) deezer_url: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::catalog) enum Candidate {
    CaaEdition(Uuid),
    DeezerEdition { album: ExternalKey, url: Url },
    NeteaseEdition { album: u64, url: Option<Url> },
    BandcampEdition { album: String, url: Option<Url> },
    MonochromeEdition { album: u64, url: Option<Url> },
    KhinsiderEdition(Url),
    CaaGroup(Uuid),
}

impl Candidate {
    fn source(&self) -> SourceId {
        match self {
            Self::CaaEdition(_) | Self::CaaGroup(_) => SourceId::CoverArtArchive,
            Self::DeezerEdition { .. } => SourceId::Deezer,
            Self::NeteaseEdition { .. } => SourceId::Netease,
            Self::BandcampEdition { .. } => SourceId::Bandcamp,
            Self::MonochromeEdition { .. } => SourceId::Monochrome,
            Self::KhinsiderEdition(_) => SourceId::Khinsider,
        }
    }

    fn group_fallback(&self) -> bool {
        matches!(self, Self::CaaGroup(_))
    }

    pub(super) async fn fetch(
        &self,
        catalog: &Catalog,
        account: &str,
    ) -> Result<Option<Image>, AuthFailure> {
        match self {
            Self::CaaEdition(mbid) | Self::CaaGroup(mbid) => {
                let Some(service) = catalog.artwork.as_ref() else {
                    return Ok(None);
                };
                let mut next = service
                    .next
                    .try_lock()
                    .map_err(|_| AuthFailure::RateLimited(1))?;
                let kind = if self.group_fallback() {
                    "release-group"
                } else {
                    "release"
                };
                service
                    .fetch(kind, *mbid, &mut next, &catalog.database)
                    .await
            }
            Self::DeezerEdition { url, .. } | Self::KhinsiderEdition(url) => {
                super::discovery::fetch_bound_cover(catalog, url.clone(), account).await
            }
            Self::BandcampEdition { album, url } => {
                super::bandcamp::fetch(catalog, DiscoveryEntity::Album, album, url.clone(), account)
                    .await
            }
            Self::MonochromeEdition { album, url } => {
                let url = if let Some(known) = url {
                    Some(known.clone())
                } else if let Some(provider) = catalog.monochrome.as_ref() {
                    provider.cover(*album).await
                } else {
                    None
                };
                let Some(url) = url else { return Ok(None) };
                super::discovery::fetch_bound_cover(catalog, url, account).await
            }
            Self::NeteaseEdition { album, url } => {
                super::netease::fetch(
                    catalog,
                    DiscoveryEntity::Album,
                    *album,
                    url.clone(),
                    account,
                )
                .await
            }
        }
    }
}

impl ReleaseEvidence {
    pub(in crate::catalog) async fn load<'e>(
        database: impl sqlx::SqliteExecutor<'e>,
        id: &str,
    ) -> Result<Self, AuthFailure> {
        sqlx::query_as(
            "SELECT
                (SELECT external_id FROM catalog_external_ids WHERE release_id=r.id AND provider='musicbrainz') AS release_mbid,
                (SELECT external_id FROM catalog_external_ids WHERE release_group_id=r.group_id AND provider='musicbrainz') AS group_mbid,
                d.discovery_id AS deezer_id, d.artwork AS deezer_url
             FROM releases r LEFT JOIN discovery_album_identities d ON d.release_id=r.id
             WHERE r.id=?",
        )
        .bind(id)
        .fetch_optional(database)
        .await?
        .ok_or(AuthFailure::ReleaseNotFound)
    }

    pub(in crate::catalog) fn ordered(&self, policy: &SourceSnapshot) -> Vec<Candidate> {
        // Stable tie-break when no explicit artwork priority was configured:
        // exact CAA, exact Deezer, then an image for the wider release group.
        let release = self
            .release_mbid
            .as_deref()
            .and_then(|id| Uuid::parse_str(id).ok());
        let group = self
            .group_mbid
            .as_deref()
            .and_then(|id| Uuid::parse_str(id).ok());
        let deezer = self
            .deezer_id
            .as_deref()
            .and_then(|id| ExternalKey::deezer(Entity::Release, id))
            .zip(
                self.deezer_url
                    .as_deref()
                    .and_then(super::discovery::trusted_cover_url),
            )
            .map(|(album, url)| Candidate::DeezerEdition { album, url });

        // Online discovery providers are stored in the existing discovery identity table.
        // Namespaced IDs are essential; a numeric Deezer ID is never a NetEase ID.
        let netease = self
            .deezer_id
            .as_deref()
            .and_then(|id| DiscoveryEntity::Album.netease_number(id))
            .map(|album| Candidate::NeteaseEdition {
                album,
                url: self.deezer_url.as_deref().and_then(cover_url),
            });
        let bandcamp = self
            .deezer_id
            .as_deref()
            .filter(|id| DiscoveryEntity::Album.bandcamp_number(id).is_some())
            .map(|album| Candidate::BandcampEdition {
                album: album.to_owned(),
                url: self
                    .deezer_url
                    .as_deref()
                    .and_then(meowwave_native_music::bandcamp_artwork::cover_url),
            });
        let monochrome = self
            .deezer_id
            .as_deref()
            .and_then(|id| DiscoveryEntity::Album.monochrome_number(id))
            .map(|album| Candidate::MonochromeEdition {
                album,
                url: self
                    .deezer_url
                    .as_deref()
                    .and_then(meowwave_native_music::monochrome_artwork::cover_url),
            });
        let khinsider = self
            .deezer_id
            .as_deref()
            .and_then(|id| DiscoveryEntity::Album.khinsider_key(id))
            .and(self.deezer_url.as_deref())
            .and_then(|raw| Url::parse(raw).ok())
            .filter(meowwave_native_music::khinsider::artwork_url)
            .map(Candidate::KhinsiderEdition);
        let mut candidates: Vec<_> = [
            release.map(Candidate::CaaEdition),
            deezer,
            netease,
            bandcamp,
            monochrome,
            khinsider,
            group.map(Candidate::CaaGroup),
        ]
        .into_iter()
        .flatten()
        .filter_map(|candidate| {
            let rule = policy.rule(SourceOperation::Artwork, candidate.source())?;
            rule.enabled.then_some((candidate, rule.priority))
        })
        .collect();
        candidates.sort_by_key(|(candidate, priority)| (candidate.group_fallback(), *priority));
        candidates
            .into_iter()
            .map(|(candidate, _)| candidate)
            .collect()
    }
}

pub(super) async fn first_available<T, Item, F>(
    items: impl IntoIterator<Item = Item>,
    fetch: impl Fn(Item) -> F,
) -> Result<Option<T>, AuthFailure>
where
    F: std::future::Future<Output = Result<Option<T>, AuthFailure>>,
{
    let mut first_error = None;
    for candidate in items {
        match fetch(candidate).await {
            Ok(Some(image)) => return Ok(Some(image)),
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    first_error.map_or(Ok(None), Err)
}
