use super::*;
use crate::metadata::deezer::DiscoveryArtist;
use std::collections::HashSet;

impl Netease {
    pub(crate) async fn import_artist_page(
        &self,
        id: &str,
    ) -> Result<DiscoveryResult, MetadataError> {
        let id = Entity::Artist
            .netease_number(id)
            .ok_or(MetadataError::Invalid)?;
        let mut page = self.page(Entity::Artist, id, true).await?;
        if !NETEASE_ARTWORK.permitted(&self.db).await {
            artwork::strip(&mut page);
        }
        Ok(page)
    }

    pub(super) async fn extend_artist_albums(
        &self,
        artist: &DiscoveryArtist,
        albums: &Result<Value, MetadataError>,
        result: &mut DiscoveryResult,
    ) {
        let mut seen: HashSet<_> = result.albums.iter().map(|album| album.id.clone()).collect();
        let mut offset = 25;
        let mut more = albums.as_ref().ok().is_some_and(|page| {
            page["albumCount"].as_u64().is_some_and(|count| count > 25)
                || mapping::rows(page, "albums").count() == 25
        });
        while more && offset < 1000 {
            let page = match self.search_kind(&artist.name, Entity::Album, offset).await {
                Ok(page) => page,
                Err(_) => {
                    result.partial = true;
                    break;
                }
            };
            let len = mapping::rows(&page, "albums").count();
            result.albums.extend(
                mapping::rows(&page, "albums")
                    .filter_map(|row| mapping::album_for_artist(row, artist))
                    .filter(|album| {
                        album
                            .artist
                            .as_ref()
                            .is_some_and(|credit| credit.id == artist.id)
                    })
                    .filter(|album| seen.insert(album.id.clone())),
            );
            offset += 25;
            more = len == 25
                && page["albumCount"]
                    .as_u64()
                    .is_none_or(|count| count > offset as u64);
        }
        result.partial |= more;
    }
}
