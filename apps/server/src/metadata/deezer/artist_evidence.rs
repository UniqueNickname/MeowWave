use super::*;
use crate::catalog::artist_evidence::{version_label, Release, Track};

// The limit on Deezer's album detail also limits its nested track list.
const EVIDENCE_TRACK_LIMIT: u32 = 100;

impl Deezer {
    // Deezer's album response gives exact track IDs but omits their ISRCs.
    // Hydrate a small sample only when the matching album already has a
    // shared barcode and compatible ordered positions, durations and credits.
    pub(crate) async fn corroborate_artist_release(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
        album: &mut Release,
        peer: &Release,
    ) -> Result<(), MetadataError> {
        self.corroborate_release_tracks(id, owner, album, peer, None)
            .await
    }

    pub(crate) async fn corroborate_release_duration(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
        album: &mut Release,
        peer: &Release,
        outliers: &[usize],
    ) -> Result<(), MetadataError> {
        if outliers.is_empty() || outliers.len() > 2 {
            return Ok(());
        }
        self.corroborate_release_tracks(id, owner, album, peer, Some(outliers))
            .await
    }

    async fn corroborate_release_tracks(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
        album: &mut Release,
        peer: &Release,
        only: Option<&[usize]>,
    ) -> Result<(), MetadataError> {
        if !mapping::valid_id(id) || !mapping::valid_id(&owner.id) {
            return Err(MetadataError::Invalid);
        }
        let raw = self
            .get(&format!("/album/{id}"), None, 0, EVIDENCE_TRACK_LIMIT)
            .await?;
        let items = rows(&raw["tracks"])?;
        if mapping::id(&raw).as_deref() != Some(id)
            || artist(&raw["artist"]).is_none_or(|artist| artist.id != owner.id)
            || raw["upc"].as_str() != album.standard_id.as_deref()
            || raw["nb_tracks"].as_u64() != Some(items.len() as u64)
            || items.len() != album.tracks.len()
        {
            return Ok(());
        }
        let mut selected: Vec<_> = items
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let expected = album.tracks.get(index)?;
                let other = peer.tracks.get(index)?;
                if expected.isrc.is_some()
                    || only.is_some_and(|indices| !indices.contains(&index))
                    || !other
                        .isrc
                        .as_deref()
                        .is_some_and(crate::catalog::artist_evidence::valid_isrc)
                    || row["title"].as_str() != Some(expected.title.as_str())
                {
                    return None;
                }
                Some((
                    index,
                    mapping::id(row)?,
                    version_label(&expected.title) == version_label(&other.title),
                ))
            })
            .collect();
        // Every translated title needs its own exact recording identifier.
        selected.sort_by_key(|(_, _, same_title)| *same_title);
        let mut selected = selected.into_iter().map(|(i, id, _)| (i, id));
        let expected_tracks = &album.tracks;
        let load = |candidate: Option<(usize, String)>| async move {
            let (index, track_id) = candidate?;
            let detail = self
                .get(&format!("/track/{track_id}"), None, 0, 1)
                .await
                .ok()?;
            let existing = expected_tracks.get(index)?;
            if mapping::id(&detail).as_deref() != Some(&track_id)
                || mapping::id(&detail["album"]).as_deref() != Some(id)
                || detail["title"].as_str() != Some(existing.title.as_str())
                || (only.is_some()
                    && (artist(&items.get(index)?["artist"])
                        .is_none_or(|artist| artist.id != owner.id)
                        || artist(&detail["artist"]).is_none_or(|artist| artist.id != owner.id)))
                || detail["duration"]
                    .as_u64()?
                    .saturating_mul(1_000)
                    .abs_diff(existing.duration_ms)
                    > if only.is_some() { 0 } else { 2_500 }
            {
                return None;
            }
            let code = detail["isrc"]
                .as_str()
                .filter(|code| crate::catalog::artist_evidence::valid_isrc(code))?;
            Some((index, code.to_owned()))
        };
        let (a, b, c, d) = tokio::join!(
            load(selected.next()),
            load(selected.next()),
            load(selected.next()),
            load(selected.next())
        );
        for (index, code) in [a, b, c, d].into_iter().flatten() {
            album.tracks[index].isrc = Some(code);
        }
        Ok(())
    }

    pub(crate) async fn artist_release_evidence(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
        admit_release_credit: bool,
        admit_track_credit: bool,
        max_tracks: usize,
    ) -> Result<Option<Release>, MetadataError> {
        if !mapping::valid_id(id) || !mapping::valid_id(&owner.id) {
            return Err(MetadataError::Invalid);
        }
        let raw = self
            .get(
                &format!("/album/{id}"),
                None,
                0,
                u32::try_from(max_tracks).map_err(|_| MetadataError::Invalid)?,
            )
            .await?;
        let credits: Vec<_> = raw["contributors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(artist)
            .collect();
        if !owner.name.is_empty()
            && credits.iter().any(|credit| {
                credit.id != owner.id
                    && crate::catalog::search_key(&credit.name)
                        == crate::catalog::search_key(&owner.name)
            })
        {
            return Ok(None);
        }
        let credited = admit_release_credit && credits.iter().any(|credit| credit.id == owner.id);
        let Some(primary) = album(&raw, None).filter(|album| {
            album.id == id
                && (credited
                    || admit_track_credit
                    || album
                        .artist
                        .as_ref()
                        .is_some_and(|artist| artist.id == owner.id))
        }) else {
            return Ok(None);
        };
        let data = &raw["tracks"];
        let Ok(items) = rows(data) else {
            return Ok(None);
        };
        let count = raw["nb_tracks"].as_u64();
        if items.is_empty()
            || items.len() > max_tracks
            || count != Some(items.len() as u64)
            || data["next"].is_string()
        {
            return Ok(None);
        }
        let mut tracks = Vec::with_capacity(items.len());
        let mut guest_track = false;
        let mut ids = HashSet::new();
        for (index, row) in items.iter().enumerate() {
            let Some(credit) = artist(&row["artist"]) else {
                return Ok(None);
            };
            let Some(track) = track(row, None) else {
                return Ok(None);
            };
            if !ids.insert(track.id) {
                return Ok(None);
            }
            // Track rows are in their canonical edition order; do not infer a
            // disc number from missing Deezer pagination fields.
            let raw_credits = track.contributors.unwrap_or_else(|| vec![credit]);
            guest_track |= raw_credits.iter().any(|credit| credit.id == owner.id);
            tracks.push(Track {
                title: track.title,
                position: (1, index as u16 + 1),
                duration_ms: track.duration_ms,
                credits: raw_credits.into_iter().map(|item| item.name).collect(),
                isrc: row["isrc"].as_str().map(str::to_owned),
            });
        }
        if !credited
            && !(admit_track_credit && guest_track)
            && !items
                .iter()
                .any(|row| artist(&row["artist"]).is_some_and(|credit| credit.id == owner.id))
        {
            return Ok(None);
        }
        Ok(Some(Release {
            title: primary.title,
            kind: primary.release_type.unwrap_or_default(),
            date: primary.release_date,
            standard_id: raw["upc"].as_str().map(str::to_owned),
            tracks,
        }))
    }
}
