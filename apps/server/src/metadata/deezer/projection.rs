use super::{DiscoveryAlbum, DiscoveryArtist, DiscoveryTrack};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ManualReleaseMerge {
    pub release_ids: [String; 2],
    pub retained_title_release_id: String,
    pub revision: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ReleaseRecordingPairs {
    pub release_id: String,
    pub peer_release_id: Option<String>,
    pub pairs: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DiscoveryResult {
    pub artists: Vec<DiscoveryArtist>,
    #[serde(skip)]
    pub(crate) artist_lookup_aliases: std::collections::BTreeMap<String, Vec<String>>,
    pub albums: Vec<DiscoveryAlbum>,
    #[serde(skip)]
    pub(crate) import_release_cards: std::collections::BTreeMap<String, DiscoveryAlbum>,
    // Fresh raw Monochrome release-track evidence; never a serialized claim.
    #[serde(skip)]
    pub(crate) complete_release_credits: std::collections::BTreeMap<String, Option<String>>,
    pub tracks: Vec<DiscoveryTrack>,
    pub partial: bool,
    pub next_offset: Option<u32>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub canonical_artists: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub release_card_aliases: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub verified_recording_aliases: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_release_recording_pairs: Option<ReleaseRecordingPairs>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub manual_release_merge_ids: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_release_merges: Vec<ManualReleaseMerge>,
}

impl DiscoveryAlbum {
    /// Only stable metadata exposed on the release listing; artwork URLs are not revisions.
    pub(crate) fn import_fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let evidence = serde_json::json!([
            self.id,
            self.title,
            self.release_date,
            self.release_type,
            self.artist.as_ref().map(|artist| &artist.id),
            self.import_track_count
        ]);
        Sha256::digest(evidence.to_string().as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}
