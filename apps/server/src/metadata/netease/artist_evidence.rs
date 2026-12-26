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
        let id = Entity::Artist
            .netease_number(&artist.id)
            .ok_or(MetadataError::Invalid)?;
        let path = format!("api/artist/{id}");
        let (text, exact) = tokio::join!(
            self.search_kind(&artist.name, Entity::Album, 0),
            self.request(&path, &[]),
        );
        if text.is_err() && exact.is_err() {
            return Err(MetadataError::Unavailable);
        }
        let searched = text
            .as_ref()
            .ok()
            .into_iter()
            .flat_map(|result| mapping::rows(result, "albums"))
            .filter_map(mapping::album)
            .filter(|item| {
                item.artist
                    .as_ref()
                    .is_some_and(|credit| credit.id == artist.id)
            });
        // A name search is relevance-ranked: primary releases from the artist's
        // public profile can be missing from its first page. Credit alone is
        // only a lead; exact album ownership is checked again before voting.
        let observed = exact
            .as_ref()
            .ok()
            .into_iter()
            .filter(|profile| profile["artist"]["id"].as_u64() == Some(id))
            .flat_map(|profile| mapping::rows(profile, "hotSongs"))
            .filter_map(mapping::track)
            .filter(|track| track.artist.id == artist.id)
            .filter_map(|track| track.album);
        Ok(mapping::unique(searched.chain(observed), |item| &item.id))
    }

    pub(crate) async fn artist_release_evidence(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
        comparison_alias: Option<&str>,
        admit_release_credit: bool,
        admit_track_credit: bool,
        max_tracks: usize,
    ) -> Result<Option<Release>, MetadataError> {
        let id = Entity::Album
            .netease_number(id)
            .ok_or(MetadataError::Invalid)?;
        let raw = self.request(&format!("api/v1/album/{id}"), &[]).await?;
        let credited = admit_release_credit
            && mapping::rows(&raw["album"], "artists")
                .filter_map(mapping::artist)
                .any(|credit| credit.id == owner.id);
        let Some(album) = mapping::album(&raw["album"]).filter(|album| {
            Entity::Album.netease_number(&album.id) == Some(id)
                && (credited
                    || admit_track_credit
                    || album
                        .artist
                        .as_ref()
                        .is_some_and(|artist| artist.id == owner.id))
        }) else {
            return Ok(None);
        };
        let Some(items) = raw["songs"].as_array().filter(|items| {
            !items.is_empty()
                && items.len() <= max_tracks
                && raw["album"]["size"].as_u64() == Some(items.len() as u64)
        }) else {
            return Ok(None);
        };
        let mut tracks = Vec::with_capacity(items.len());
        let mut primary_track = false;
        let mut guest_track = false;
        let mut ids = std::collections::HashSet::new();
        for (index, row) in items.iter().enumerate() {
            let Some(track) = mapping::track(row).filter(|track| {
                track
                    .album
                    .as_ref()
                    .is_some_and(|edition| edition.id == album.id)
            }) else {
                return Ok(None);
            };
            if !ids.insert(track.id) {
                return Ok(None);
            }
            primary_track |= track.artist.id == owner.id;
            let credits = track.contributors.unwrap_or_else(|| vec![track.artist]);
            guest_track |= credits.iter().any(|credit| credit.id == owner.id);
            tracks.push(Track {
                title: track.title,
                position: (1, index as u16 + 1),
                duration_ms: track.duration_ms,
                // A provider alias changes only how the exact owner credit is
                // compared. It must not mask a different collaborator's ID.
                credits: credits
                    .into_iter()
                    .map(|item| {
                        if item.id == owner.id {
                            comparison_alias.map(str::to_owned).unwrap_or(item.name)
                        } else {
                            item.name
                        }
                    })
                    .collect(),
                isrc: row["isrc"].as_str().map(str::to_owned),
            });
        }
        Ok(
            (primary_track || credited || (admit_track_credit && guest_track)).then_some(Release {
                title: album.title,
                kind: album.release_type.unwrap_or_default(),
                date: album.release_date,
                standard_id: raw["album"]["upc"].as_str().map(str::to_owned),
                tracks,
            }),
        )
    }
}
