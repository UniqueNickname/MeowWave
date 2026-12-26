use super::*;

pub(crate) struct AliasEvidence {
    pub(crate) track: DiscoveryTrack,
    pub(crate) isrc: Option<String>,
    pub(crate) disc: Option<u64>,
    pub(crate) position: Option<u64>,
    pub(crate) upc: Option<String>,
    pub(crate) track_count: Option<u64>,
}

impl Deezer {
    pub(in crate::metadata) fn metadata_http(&self) -> &Client {
        &self.http
    }

    pub(crate) async fn credited_recording_evidence(
        &self,
        id: &str,
    ) -> Result<(DiscoveryTrack, Option<String>), MetadataError> {
        if !mapping::valid_id(id) {
            return Err(MetadataError::Invalid);
        }
        let value = self.get(&format!("/track/{id}"), None, 0, 1).await?;
        let track = track(&value, None)
            .filter(|track| track.id == id)
            .ok_or(MetadataError::InvalidResponse)?;
        let isrc = value["isrc"]
            .as_str()
            .filter(|code| crate::catalog::artist_evidence::valid_isrc(code))
            .map(str::to_owned);
        Ok((track, isrc))
    }

    pub(crate) async fn release_pair_credit_evidence(
        &self,
        id: &str,
    ) -> Result<(DiscoveryTrack, Option<String>), MetadataError> {
        if !mapping::valid_id(id) {
            return Err(MetadataError::Invalid);
        }
        let value = self.get(&format!("/track/{id}"), None, 0, 1).await?;
        // Unlike the display projection, a proof cannot silently truncate
        // or skip incomplete/invalid provider credits.
        let contributors = value["contributors"]
            .as_array()
            .filter(|list| {
                list.len() <= 50 && list.iter().all(|row| mapping::artist(row).is_some())
            })
            .ok_or(MetadataError::InvalidResponse)?;
        if contributors.is_empty() || mapping::artist(&value["artist"]).is_none() {
            return Err(MetadataError::InvalidResponse);
        }
        let track = track(&value, None)
            .filter(|track| track.id == id)
            .ok_or(MetadataError::InvalidResponse)?;
        let isrc = value["isrc"]
            .as_str()
            .map(str::to_ascii_uppercase)
            .filter(|code| crate::catalog::artist_evidence::valid_isrc(code));
        Ok((track, isrc))
    }

    /// Look up a provider-issued recording code, and verify the response
    /// before using the exact artist IDs and complete credit list as evidence.
    pub(crate) async fn recording_by_isrc(
        &self,
        code: &str,
    ) -> Result<DiscoveryTrack, MetadataError> {
        if !crate::catalog::artist_evidence::valid_isrc(code) {
            return Err(MetadataError::Invalid);
        }
        let row = self.get(&format!("/track/isrc:{code}"), None, 0, 1).await?;
        if row["isrc"].as_str() != Some(code) {
            return Err(MetadataError::InvalidResponse);
        }
        track(&row, None)
            .filter(|recording| recording.contributors.is_some())
            .ok_or(MetadataError::InvalidResponse)
    }

    pub(crate) async fn alias_evidence(&self, id: &str) -> Result<AliasEvidence, MetadataError> {
        if !mapping::valid_id(id) {
            return Err(MetadataError::Invalid);
        }
        let data = self.get(&format!("/track/{id}"), None, 0, 1).await?;
        let track = track(&data, None).ok_or(MetadataError::InvalidResponse)?;
        if track.id != id {
            return Err(MetadataError::InvalidResponse);
        }
        let mut upc = None;
        let mut track_count = None;
        if let Some(album) = &track.album {
            if let Ok(value) = self.get(&format!("/album/{}", album.id), None, 0, 1).await {
                if mapping::album(&value, None).is_some_and(|item| item.id == album.id) {
                    upc = value
                        .get("upc")
                        .and_then(Value::as_str)
                        .filter(|value| {
                            matches!(value.len(), 12..=14)
                                && value.bytes().all(|byte| byte.is_ascii_digit())
                        })
                        .map(str::to_owned);
                    track_count = value
                        .get("nb_tracks")
                        .and_then(Value::as_u64)
                        .filter(|count| *count > 0);
                }
            }
        }
        Ok(AliasEvidence {
            track,
            isrc: data.get("isrc").and_then(Value::as_str).map(str::to_owned),
            disc: data
                .get("disk_number")
                .and_then(Value::as_u64)
                .filter(|value| *value > 0),
            position: data
                .get("track_position")
                .and_then(Value::as_u64)
                .filter(|value| *value > 0),
            upc,
            track_count,
        })
    }
}
