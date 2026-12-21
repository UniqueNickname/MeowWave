use super::{DiscoveryAlbum, DiscoveryArtist, DiscoveryTrack};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ManualReleaseMerge {
    pub release_ids: [String; 2],
    pub retained_title_release_id: String,
    pub revision: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DiscoveryResult {
    pub artists: Vec<DiscoveryArtist>,
    #[serde(skip)]
    pub(crate) artist_lookup_aliases: std::collections::BTreeMap<String, Vec<String>>,
    pub albums: Vec<DiscoveryAlbum>,
    pub tracks: Vec<DiscoveryTrack>,
    pub partial: bool,
    pub next_offset: Option<u32>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub canonical_artists: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub release_card_aliases: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub verified_recording_aliases: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub manual_release_merge_ids: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_release_merges: Vec<ManualReleaseMerge>,
}
