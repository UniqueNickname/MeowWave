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
}

impl<'a> Provider<'a> {
    fn for_artist(catalog: &'a Catalog, artist: &DiscoveryArtist) -> Option<Self> {
        if deezer(artist) {
            catalog.discovery.as_ref().map(Self::Deezer)
        } else if mono(artist) {
            catalog.monochrome.as_ref().map(Self::Monochrome)
        } else if netease(artist) {
            catalog.netease.as_deref().map(Self::Netease)
        } else {
            None
        }
    }

    async fn discography(
        self,
        artist: &DiscoveryArtist,
    ) -> Result<Vec<DiscoveryAlbum>, MetadataError> {
        match self {
            Self::Deezer(client) => client.recent_artist_releases(artist).await,
            Self::Monochrome(client) => client.artist_release_candidates(artist).await,
            Self::Netease(client) => client.artist_release_candidates(artist).await,
        }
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
        }
    }
}

pub(super) async fn compare(
    catalog: &Catalog,
    a: &DiscoveryArtist,
    b: &DiscoveryArtist,
) -> Option<Proof> {
    let left = Provider::for_artist(catalog, a)?;
    let right = Provider::for_artist(catalog, b)?;
    let (lx, rx) = tokio::join!(left.discography(a), right.discography(b));
    let (lx, rx) = (lx.ok()?, rx.ok()?);
    let mut editions = Vec::new();
    let mut left_evidence = Vec::new();
    let mut right_evidence = Vec::new();
    for (x, y) in candidates(&lx, &rx) {
        let (dx, my) = tokio::join!(left.evidence(x, a), right.evidence(y, b));
        if let (Ok(Some(dx)), Ok(Some(my))) = (dx, my) {
            if artist_evidence::same_edition(&dx, &my) {
                editions.push((x.to_owned(), y.to_owned()));
            }
            left_evidence.push(dx);
            right_evidence.push(my);
        }
        if let Some(method) = artist_evidence::compare(&left_evidence, &right_evidence) {
            return Some(Proof { method, editions });
        }
    }
    None
}
