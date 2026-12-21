use super::*;
use crate::catalog::artist_evidence::{Release, Track};
use crate::metadata::deezer::{DiscoveryArtist, DiscoveryTrack};

impl Monochrome {
    pub(crate) async fn artist_release_bundle(
        &self,
        artist: &DiscoveryArtist,
    ) -> Result<(Vec<DiscoveryAlbum>, BTreeMap<String, Release>), MetadataError> {
        let id = Entity::Artist
            .monochrome_number(&artist.id)
            .ok_or(MetadataError::Invalid)?;
        let raw = self.artist_value(id).await?;
        let mut seen = HashSet::new();
        let mut albums = Vec::new();
        let mut evidence = BTreeMap::new();
        for row in ["albums", "releases", "singles"]
            .into_iter()
            .flat_map(|key| projection::items(&raw, key))
            .take(100)
        {
            let Some(album) = projection::release(row, false) else {
                continue;
            };
            if !seen.insert(album.id.clone()) {
                continue;
            }
            // The artist endpoint sometimes embeds the whole ordered album.
            // Incomplete projections still require the exact release endpoint.
            if row["trackCount"].as_u64().is_some() {
                if let Some(bundle) = edition(row, artist, false) {
                    evidence.insert(album.id.clone(), bundle);
                }
            }
            albums.push(album);
        }
        Ok((albums, evidence))
    }

    pub(crate) async fn credited_codes(
        &self,
        owner: &DiscoveryArtist,
        query: Option<&str>,
        exact_title: bool,
    ) -> Result<Vec<(DiscoveryTrack, String)>, MetadataError> {
        let (raw, collection) = if let Some(query) = query {
            super::super::phrase(query)?;
            (
                self.request(Route::Tracks(query), MONOCHROME).await?,
                "tracks",
            )
        } else {
            let id = Entity::Artist
                .monochrome_number(&owner.id)
                .ok_or(MetadataError::Invalid)?;
            (self.artist_value(id).await?, "topTracks")
        };
        Ok(projection::items(&raw, collection)
            .iter()
            .take(12)
            .filter_map(|row| {
                let track = projection::track(row, false, None)?;
                if !std::iter::once(&track.artist)
                    .chain(track.contributors.iter().flatten())
                    .any(|artist| artist.id == owner.id)
                    || exact_title
                        && query.is_some_and(|expected| {
                            crate::catalog::artist_evidence::version_label(expected)
                                != crate::catalog::artist_evidence::version_label(&track.title)
                        })
                {
                    return None;
                }
                Some((track, projection::isrc(row)?))
            })
            .collect())
    }

    pub(crate) async fn artist_release_evidence(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
        admit_release_credit: bool,
    ) -> Result<Option<Release>, MetadataError> {
        let number = Entity::Album
            .monochrome_number(id)
            .ok_or(MetadataError::Invalid)?;
        let raw = self.release_value(number, MONOCHROME).await?;
        Ok(edition(&raw, owner, admit_release_credit))
    }
}

fn edition(raw: &Value, owner: &DiscoveryArtist, admit_release_credit: bool) -> Option<Release> {
    let number = projection::id(raw, "releaseId")?;
    let credits: Vec<_> = projection::items(raw, "artists")
        .iter()
        .filter_map(|row| projection::artist(row, false))
        .collect();
    if !owner.name.is_empty()
        && credits.iter().any(|credit| {
            credit.id != owner.id
                && crate::catalog::search_key(&credit.name)
                    == crate::catalog::search_key(&owner.name)
        })
    {
        return None;
    }
    let credited = admit_release_credit && credits.iter().any(|credit| credit.id == owner.id);
    let album = projection::release(raw, false).filter(|album| {
        credited
            || album
                .artist
                .as_ref()
                .is_some_and(|artist| artist.id == owner.id)
    })?;
    let items = projection::items(raw, "tracks");
    if items.is_empty()
        || items.len() > 100
        || raw["trackCount"]
            .as_u64()
            .is_some_and(|count| count != items.len() as u64)
    {
        return None;
    }
    let mut ordered: Vec<_> = items.iter().collect();
    ordered.sort_by_key(|row| projection::positions(row));
    let mut previous = (0, 0);
    let mut tracks = Vec::with_capacity(ordered.len());
    let mut primary_track = false;
    for (index, row) in ordered.into_iter().enumerate() {
        if projection::parent_id(row).is_some_and(|parent| parent != number) {
            return None;
        }
        let position = projection::positions(row);
        if position <= previous
            || position.0 == 0
            || position.1 == 0
            || position.0 == u64::MAX
            || position.1 == u64::MAX
        {
            return None;
        }
        previous = position;
        let track = projection::track(row, false, None)?;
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
    (primary_track || credited).then_some(Release {
        title: album.title,
        kind: album.release_type.unwrap_or_default(),
        date: album.release_date,
        standard_id: raw["upc"].as_str().map(str::to_owned),
        tracks,
    })
}
