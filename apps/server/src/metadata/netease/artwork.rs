//! Exact album and recording identifiers only. Never build an image URL from a
//! numeric picture ID, and never use titles to join covers across recordings.
use std::collections::{HashMap, HashSet};

use super::*;

fn strip_artist(artist: &mut crate::metadata::deezer::DiscoveryArtist) {
    artist.artwork = None;
}

fn strip_album(album: &mut crate::metadata::deezer::DiscoveryAlbum) {
    album.artwork = None;
    if let Some(artist) = &mut album.artist {
        strip_artist(artist);
    }
}

pub(super) fn strip(result: &mut DiscoveryResult) {
    result.artists.iter_mut().for_each(strip_artist);
    result.albums.iter_mut().for_each(strip_album);
    for track in &mut result.tracks {
        strip_artist(&mut track.artist);
        if let Some(artists) = &mut track.contributors {
            artists.iter_mut().for_each(strip_artist);
        }
        if let Some(album) = &mut track.album {
            strip_album(album);
        }
    }
}

impl Netease {
    pub(super) async fn enrich_covers(&self, result: &mut DiscoveryResult) {
        let requested: HashSet<_> = result
            .tracks
            .iter()
            .filter(|track| {
                track
                    .album
                    .as_ref()
                    .is_some_and(|album| album.artwork.is_none())
            })
            .filter_map(|track| Entity::Track.netease_number(&track.id))
            .take(25)
            .collect();
        if requested.is_empty() {
            return;
        }
        let Ok(ids) = serde_json::to_string(&requested) else {
            return;
        };
        let Ok(data) = self
            .request_as("api/song/detail/", &[("ids", &ids)], NETEASE_ARTWORK)
            .await
        else {
            return;
        };
        let covers: HashMap<_, _> = mapping::rows(&data, "songs")
            .filter_map(|value| {
                let id = value["id"].as_u64().filter(|id| requested.contains(id))?;
                let album =
                    mapping::album(&value["album"]).or_else(|| mapping::album(&value["al"]))?;
                let cover = album.artwork?;
                Some((id, (album.id, cover)))
            })
            .collect();
        for track in &mut result.tracks {
            if let Some((album_id, cover)) = Entity::Track
                .netease_number(&track.id)
                .and_then(|id| covers.get(&id))
            {
                if let Some(album) = &mut track.album {
                    if &album.id == album_id && album.artwork.is_none() {
                        album.artwork = Some(cover.clone());
                    }
                }
            }
        }
    }

    pub(crate) async fn exact_cover(&self, kind: Entity, id: u64) -> Option<Url> {
        let album = match kind {
            Entity::Album => {
                let data = self
                    .request_as(&format!("api/v1/album/{id}"), &[], NETEASE_ARTWORK)
                    .await
                    .ok()?;
                if data["album"]["id"].as_u64() != Some(id) {
                    return None;
                }
                mapping::album(&data["album"])?
            }
            Entity::Track => {
                let data = self
                    .request_as(
                        "api/song/detail/",
                        &[("ids", &format!("[{id}]"))],
                        NETEASE_ARTWORK,
                    )
                    .await
                    .ok()?;
                let song =
                    mapping::rows(&data, "songs").find(|song| song["id"].as_u64() == Some(id))?;
                mapping::album(&song["album"]).or_else(|| mapping::album(&song["al"]))?
            }
            Entity::Artist => return None,
        };
        meowwave_native_music::netease_artwork::cover_url(album.artwork.as_deref()?)
    }
}
