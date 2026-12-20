use super::*;
use crate::{
    catalog::artist_evidence::{Release, Track},
    metadata::deezer::{DiscoveryAlbum, DiscoveryArtist},
};

impl Netease {
    pub(crate) async fn artist_release_candidates(
        &self,
        artist: &DiscoveryArtist,
    ) -> Result<Vec<DiscoveryAlbum>, MetadataError> {
        let name = &artist.name;
        let data = self.search_kind(name, Entity::Album, 0).await?;
        Ok(mapping::unique(
            mapping::rows(&data, "albums")
                .filter_map(mapping::album)
                .filter(|item| {
                    item.artist
                        .as_ref()
                        .is_some_and(|credit| credit.id == artist.id)
                }),
            |item| &item.id,
        ))
    }

    pub(crate) async fn artist_release_evidence(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
    ) -> Result<Option<Release>, MetadataError> {
        let id = Entity::Album
            .netease_number(id)
            .ok_or(MetadataError::Invalid)?;
        let raw = self.request(&format!("api/v1/album/{id}"), &[]).await?;
        let Some(album) = mapping::album(&raw["album"]).filter(|album| {
            Entity::Album.netease_number(&album.id) == Some(id)
                && album
                    .artist
                    .as_ref()
                    .is_some_and(|artist| artist.id == owner.id)
        }) else {
            return Ok(None);
        };
        let Some(items) = raw["songs"].as_array().filter(|items| {
            !items.is_empty()
                && items.len() <= 100
                && raw["album"]["size"].as_u64() == Some(items.len() as u64)
        }) else {
            return Ok(None);
        };
        let mut tracks = Vec::with_capacity(items.len());
        let mut primary_track = false;
        for (index, row) in items.iter().enumerate() {
            let Some(track) = mapping::track(row).filter(|track| {
                track
                    .album
                    .as_ref()
                    .is_some_and(|edition| edition.id == album.id)
            }) else {
                return Ok(None);
            };
            primary_track |= track.artist.id == owner.id;
            let credits = track.contributors.unwrap_or_else(|| vec![track.artist]);
            tracks.push(Track {
                title: track.title,
                position: (1, index as u16 + 1),
                duration_ms: track.duration_ms,
                credits: credits.into_iter().map(|item| item.name).collect(),
                isrc: row["isrc"].as_str().map(str::to_owned),
            });
        }
        Ok(primary_track.then_some(Release {
            title: album.title,
            kind: album.release_type.unwrap_or_default(),
            date: album.release_date,
            standard_id: raw["album"]["upc"].as_str().map(str::to_owned),
            tracks,
        }))
    }
}
