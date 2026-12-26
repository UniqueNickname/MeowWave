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
                if let Some(bundle) = edition(row, artist, false, false, 100) {
                    evidence.insert(album.id.clone(), bundle);
                }
            }
            albums.push(album);
        }
        Ok((albums, evidence))
    }

    pub(crate) async fn reserve_rename_probe(&self, artist: &str) -> bool {
        let Some(id) = Entity::Artist.monochrome_number(artist) else {
            return false;
        };
        let now = Instant::now();
        let mut attempts = self.rename_attempts.lock().await;
        attempts.retain(|_, next| *next > now);
        if attempts.contains_key(&id) || attempts.len() >= 128 {
            return false;
        }
        attempts.insert(id, now + std::time::Duration::from_secs(180));
        true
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
        admit_track_credit: bool,
        max_tracks: usize,
    ) -> Result<Option<Release>, MetadataError> {
        let number = Entity::Album
            .monochrome_number(id)
            .ok_or(MetadataError::Invalid)?;
        let raw = self.release_value(number, MONOCHROME).await?;
        Ok(edition(
            &raw,
            owner,
            admit_release_credit,
            admit_track_credit,
            max_tracks,
        ))
    }
}

fn edition(
    raw: &Value,
    owner: &DiscoveryArtist,
    admit_release_credit: bool,
    admit_track_credit: bool,
    max_tracks: usize,
) -> Option<Release> {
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
            || admit_track_credit
            || album
                .artist
                .as_ref()
                .is_some_and(|artist| artist.id == owner.id)
    })?;
    let items = projection::items(raw, "tracks");
    if items.is_empty()
        || items.len() > max_tracks
        || raw["trackCount"]
            .as_u64()
            .is_some_and(|count| count != items.len() as u64)
    {
        return None;
    }
    let ordered = observed_order(raw, items, number)?;
    let mut tracks = Vec::with_capacity(ordered.len());
    let mut primary_track = false;
    let mut guest_track = false;
    let mut ids = HashSet::new();
    for (index, row) in ordered.into_iter().enumerate() {
        if !ids.insert(projection::id(row, "trackId")?)
            || projection::parent_id(row).is_some_and(|parent| parent != number)
        {
            return None;
        }
        let track = projection::track(row, false, None)?;
        primary_track |= track.artist.id == owner.id;
        guest_track |= track
            .contributors
            .iter()
            .flatten()
            .any(|credit| credit.id == owner.id);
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
    (primary_track || credited || (admit_track_credit && guest_track)).then_some(Release {
        title: album.title,
        kind: album.release_type.unwrap_or_default(),
        date: album.release_date,
        standard_id: raw["upc"].as_str().map(str::to_owned),
        tracks,
    })
}

// Some complete Monochrome releases publish 1 as the track number of
// every row while still ordering the array by disk and song. That sentinel
// is not a real position. Keep the observed array order only for this exact
// shape after checking the declared count, parent IDs and ordered disks.
// The peer's full ordered track list is still required to prove anything.
fn observed_order<'a>(raw: &Value, items: &'a [Value], release: u64) -> Option<Vec<&'a Value>> {
    let mut ordered: Vec<_> = items.iter().collect();
    if items.len() > 1
        && items.iter().all(|row| projection::positions(row).1 == 1)
        && items
            .windows(2)
            .any(|pair| projection::positions(&pair[0]).0 == projection::positions(&pair[1]).0)
    {
        if raw["trackCount"].as_u64() != Some(items.len() as u64)
            || items
                .iter()
                .any(|row| projection::parent_id(row) != Some(release))
        {
            return None;
        }
        let mut previous = 1;
        for (index, row) in items.iter().enumerate() {
            let disk = projection::positions(row).0;
            if disk != previous && disk != previous + 1 {
                return None;
            }
            if index == 0 && disk != 1 {
                return None;
            }
            previous = disk;
        }
        if raw["discCount"]
            .as_u64()
            .is_some_and(|count| count != previous)
        {
            return None;
        }
    } else {
        ordered.sort_by_key(|row| projection::positions(row));
        let mut previous = (0, 0);
        for row in &ordered {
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
        }
    }
    Some(ordered)
}

#[cfg(test)]
mod tests;
