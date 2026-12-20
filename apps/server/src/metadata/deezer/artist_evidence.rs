use super::*;
use crate::catalog::artist_evidence::{Release, Track};

// The limit on Deezer's album detail also limits its nested track list.
const EVIDENCE_TRACK_LIMIT: u32 = 100;

impl Deezer {
    pub(crate) async fn artist_release_evidence(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
    ) -> Result<Option<Release>, MetadataError> {
        if !mapping::valid_id(id) || !mapping::valid_id(&owner.id) {
            return Err(MetadataError::Invalid);
        }
        let raw = self
            .get(&format!("/album/{id}"), None, 0, EVIDENCE_TRACK_LIMIT)
            .await?;
        let Some(primary) = album(&raw, None).filter(|album| {
            album.id == id
                && album
                    .artist
                    .as_ref()
                    .is_some_and(|artist| artist.id == owner.id)
        }) else {
            return Ok(None);
        };
        let data = &raw["tracks"];
        let Ok(items) = rows(data) else {
            return Ok(None);
        };
        let count = raw["nb_tracks"].as_u64();
        if items.is_empty()
            || items.len() > EVIDENCE_TRACK_LIMIT as usize
            || count != Some(items.len() as u64)
            || data["next"].is_string()
        {
            return Ok(None);
        }
        let mut tracks = Vec::with_capacity(items.len());
        for (index, row) in items.iter().enumerate() {
            let Some(credit) = artist(&row["artist"]) else {
                return Ok(None);
            };
            let Some(track) = track(row, None) else {
                return Ok(None);
            };
            // Track rows are in their canonical edition order; do not infer a
            // disc number from missing Deezer pagination fields.
            let raw_credits = track.contributors.unwrap_or_else(|| vec![credit]);
            tracks.push(Track {
                title: track.title,
                position: (1, index as u16 + 1),
                duration_ms: track.duration_ms,
                credits: raw_credits.into_iter().map(|item| item.name).collect(),
                isrc: row["isrc"].as_str().map(str::to_owned),
            });
        }
        if !items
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
