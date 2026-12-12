use super::{album, artist, mapping, rows, track, unique, Deezer, DiscoveryArtist, DiscoveryTrack};
use crate::metadata::MetadataError;

pub(crate) struct ArtistRadioMetadata {
    pub(crate) artist: DiscoveryArtist,
    pub(crate) related: Option<Vec<DiscoveryArtist>>,
    pub(crate) tracks: Vec<DiscoveryTrack>,
    pub(crate) partial: bool,
}

impl Deezer {
    pub(crate) async fn related_artists(
        &self,
        id: &str,
    ) -> Result<Vec<DiscoveryArtist>, MetadataError> {
        if !mapping::valid_id(id) {
            return Err(MetadataError::Invalid);
        }
        let data = self
            .get(&format!("/artist/{id}/related"), None, 0, 20)
            .await?;
        Ok(unique(
            rows(&data)?
                .iter()
                .take(20)
                .filter_map(artist)
                .filter(|a| a.id != id),
            |artist| &artist.id,
        ))
    }

    pub(crate) async fn artist_radio(
        &self,
        id: &str,
    ) -> Result<ArtistRadioMetadata, MetadataError> {
        let artist = self.artist_identity(id).await?;
        // Use the provider's actual radio, not just a local approximation
        // made from a handful of top tracks.
        let (radio, top, release, related) = tokio::join!(
            self.radio_tracks(id),
            self.top_tracks(id, 10),
            self.release_sample(id),
            self.related_artists(id),
        );
        let radio_available = radio.as_ref().is_ok_and(|tracks| !tracks.is_empty());
        let mut partial = !radio_available || top.is_err() || release.is_err() || related.is_err();
        let mut tracks = radio.unwrap_or_default();
        tracks.extend(top.unwrap_or_default());
        tracks.extend(release.unwrap_or_default());
        let mut related = related.ok();
        // Direct radio already provides tracks of other artists. Only sample
        // their top tracks when that endpoint did not return usable music.
        if let Some(artists) = related.as_ref().filter(|_| !radio_available) {
            let (first, second, third) = tokio::join!(
                self.related_top(artists.first()),
                self.related_top(artists.get(1)),
                self.related_top(artists.get(2)),
            );
            for result in [first, second, third] {
                partial |= result.is_err();
                tracks.extend(result.unwrap_or_default());
            }
        }
        if radio_available {
            let neighbors = tracks
                .iter()
                .filter(|track| track.artist.id != id)
                .map(|track| track.artist.clone());
            related = Some(unique(
                neighbors.chain(related.unwrap_or_default()),
                |artist| &artist.id,
            ));
        }
        Ok(ArtistRadioMetadata {
            artist,
            related,
            tracks: unique(tracks.into_iter(), |t| &t.id),
            partial,
        })
    }

    async fn radio_tracks(&self, id: &str) -> Result<Vec<DiscoveryTrack>, MetadataError> {
        let data = self
            .get(&format!("/artist/{id}/radio"), None, 0, 50)
            .await?;
        Ok(unique(
            rows(&data)?
                .iter()
                .take(50)
                .filter_map(|row| track(row, None)),
            |track| &track.id,
        ))
    }

    async fn related_top(
        &self,
        artist: Option<&DiscoveryArtist>,
    ) -> Result<Vec<DiscoveryTrack>, MetadataError> {
        match artist {
            Some(artist) => self.top_tracks(&artist.id, 5).await,
            None => Ok(Vec::new()),
        }
    }

    async fn top_tracks(&self, id: &str, limit: u32) -> Result<Vec<DiscoveryTrack>, MetadataError> {
        let data = self
            .get(&format!("/artist/{id}/top"), None, 0, limit)
            .await?;
        Ok(rows(&data)?
            .iter()
            .take(limit as usize)
            .filter_map(|row| track(row, None))
            .filter(|track| track.artist.id == id)
            .collect())
    }

    async fn release_sample(&self, id: &str) -> Result<Vec<DiscoveryTrack>, MetadataError> {
        let albums = self
            .get(&format!("/artist/{id}/albums"), None, 0, 5)
            .await?;
        let Some(release) = rows(&albums)?
            .iter()
            .take(5)
            .find_map(|value| album(value, None))
        else {
            return Ok(Vec::new());
        };
        let data = self
            .get(&format!("/album/{}/tracks", release.id), None, 0, 5)
            .await?;
        Ok(rows(&data)?
            .iter()
            .take(5)
            .filter_map(|row| track(row, Some(&release)))
            .filter(|track| track.artist.id == id)
            .collect())
    }
}
