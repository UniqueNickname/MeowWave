use super::*;
use crate::catalog::artist_evidence::{Release, Track};
use crate::metadata::deezer::DiscoveryArtist;

impl Monochrome {
    pub(crate) async fn artist_release_candidates(
        &self,
        artist: &DiscoveryArtist,
    ) -> Result<Vec<DiscoveryAlbum>, MetadataError> {
        let id = Entity::Artist
            .monochrome_number(&artist.id)
            .ok_or(MetadataError::Invalid)?;
        let raw = self.artist_value(id).await?;
        let mut seen = HashSet::new();
        Ok(["albums", "releases", "singles"]
            .into_iter()
            .flat_map(|key| projection::items(&raw, key))
            .take(100)
            .filter_map(|row| projection::release(row, false))
            .filter(|album| seen.insert(album.id.clone()))
            .collect())
    }

    pub(crate) async fn artist_release_evidence(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
    ) -> Result<Option<Release>, MetadataError> {
        let number = Entity::Album
            .monochrome_number(id)
            .ok_or(MetadataError::Invalid)?;
        let raw = self.release_value(number, MONOCHROME).await?;
        let Some(album) = projection::release(&raw, false).filter(|album| {
            album
                .artist
                .as_ref()
                .is_some_and(|artist| artist.id == owner.id)
        }) else {
            return Ok(None);
        };
        let items = projection::items(&raw, "tracks");
        if items.is_empty()
            || items.len() > 100
            || raw["trackCount"]
                .as_u64()
                .is_some_and(|count| count != items.len() as u64)
        {
            return Ok(None);
        }
        let mut ordered: Vec<_> = items.iter().collect();
        ordered.sort_by_key(|row| projection::positions(row));
        let mut previous = (0, 0);
        let mut tracks = Vec::with_capacity(ordered.len());
        let mut primary_track = false;
        for (index, row) in ordered.into_iter().enumerate() {
            if projection::parent_id(row).is_some_and(|parent| parent != number) {
                return Ok(None);
            }
            let position = projection::positions(row);
            if position <= previous
                || position.0 == 0
                || position.1 == 0
                || position.0 == u64::MAX
                || position.1 == u64::MAX
            {
                return Ok(None);
            }
            previous = position;
            let Some(track) = projection::track(row, false, None) else {
                return Ok(None);
            };
            primary_track |= track.artist.id == owner.id;
            let mut credits = vec![track.artist.name];
            credits.extend(
                track
                    .contributors
                    .unwrap_or_default()
                    .into_iter()
                    .map(|item| item.name),
            );
            tracks.push(Track {
                title: track.title,
                position: (1, index as u16 + 1),
                duration_ms: track.duration_ms,
                credits,
                isrc: projection::isrc(row),
            });
        }
        Ok(primary_track.then_some(Release {
            title: album.title,
            kind: album.release_type.unwrap_or_default(),
            date: album.release_date,
            standard_id: raw["upc"].as_str().map(str::to_owned),
            tracks,
        }))
    }
}
