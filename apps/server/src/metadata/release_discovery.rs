use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{MetadataError, MetadataResult, MusicBrainz, Release, ReleaseGroup, DAY};

#[derive(Deserialize, Serialize)]
pub(crate) struct ReleaseGroupPage {
    #[serde(rename = "release-groups", default)]
    pub(crate) groups: Vec<ReleaseGroupResult>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ReleaseGroupResult {
    #[serde(flatten)]
    pub(crate) group: ReleaseGroup,
    #[serde(default)]
    pub(crate) releases: Vec<Edition>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Edition {
    pub(crate) id: Uuid,
    pub(crate) date: Option<String>,
    pub(crate) status: Option<String>,
}

impl MusicBrainz {
    pub(crate) async fn release_with_recording_links(
        &self,
        id: Uuid,
    ) -> Result<MetadataResult<Release>, MetadataError> {
        let result: MetadataResult<Release> = self.get(
            &format!("release/{id}"),
            &[("inc", "artist-credits+recordings+release-groups+media+recording-level-rels+url-rels+isrcs".into())],
        ).await?;
        super::check_identity(result, id, |release| release.id)
    }

    pub(crate) async fn new_release_groups(
        &self,
        artist: Uuid,
        from: Date,
        to: Date,
    ) -> Result<MetadataResult<ReleaseGroupPage>, MetadataError> {
        let query = format!(
            "arid:{artist} AND firstreleasedate:[{from} TO {to}] AND status:official AND (primarytype:album OR primarytype:ep OR primarytype:single)"
        );
        self.get_with_ttl(
            "release-group",
            &[("query", query), ("limit", "25".into())],
            DAY / 96,
        )
        .await
    }

    pub(crate) async fn official_release(
        &self,
        id: Uuid,
    ) -> Result<Option<Release>, MetadataError> {
        let result = self.release(id).await?;
        if result.stale {
            return Err(MetadataError::Unavailable);
        }
        Ok(result
            .data
            .filter(|item| item.status.as_deref() == Some("Official")))
    }
}
