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
                            matches!(value.len(), 12 | 13 | 14)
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
