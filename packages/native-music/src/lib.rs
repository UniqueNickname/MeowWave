//! Portable native music source adapters shared by Client and Storage.
use serde::{Deserialize, Serialize};

pub mod artwork_upload;
pub mod audio_provenance;
pub mod bandcamp;
pub mod bandcamp_artwork;
#[cfg(feature = "catalog-snapshot")]
pub mod catalog_snapshot;
pub mod discovery_id;
mod hitmos;
pub mod khinsider;
pub mod lyrics;
pub mod matching;
pub mod media_layout;
mod netease;
pub mod netease_artwork;
pub mod provider_registry;
pub mod search_trace;
pub mod source_assessment;
pub mod source_resolution;
pub mod source_statistics;
mod ytdlp;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicProvider {
    Youtube,
    Soundcloud,
    HitmosFm,
    Bandcamp,
    Netease,
    Khinsider,
}

/// Discovery surfaces are separate from the stable audio-source namespace.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicSearchProvider {
    Youtube,
    YoutubeMusic,
    YoutubeMusicAlbum,
    Soundcloud,
    HitmosFm,
    Bandcamp,
    Netease,
    Khinsider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MusicError {
    ProviderUnavailable,
    YtDlpMissing,
    ProviderAuthenticationRequired,
    ProviderTimeout,
    ProviderFailed,
    InvalidQuery,
    DiscoveryBusy,
    AuthRequired,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct ExternalTrack {
    pub provider: MusicProvider,
    pub external_id: String,
    pub title: String,
    pub channel: Option<String>,
    // Explicit extractor artist credits, not arbitrary uploader/channel names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artists: Vec<String>,
    pub duration_ms: Option<u64>,
}

pub struct PreparedAudio {
    pub path: std::path::PathBuf,
    pub directory: tempfile::TempDir,
    pub expected_duration_ms: Option<u64>,
}

impl MusicSearchProvider {
    pub fn search(
        self,
        query: &str,
        current: impl Fn() -> bool,
    ) -> Result<Vec<ExternalTrack>, MusicError> {
        self.search_for(query, &[], current)
    }

    /// The caller may supply catalog titles and verified aliases for the
    /// metadata lookup budget; these do not authorize a recording match.
    pub fn search_for(
        self,
        query: &str,
        titles: &[String],
        current: impl Fn() -> bool,
    ) -> Result<Vec<ExternalTrack>, MusicError> {
        search_trace::event(
            "provider_search_started",
            || serde_json::json!({"provider": self, "query": search_trace::label(query, 200)}),
        );
        if !current() {
            search_trace::event(
                "provider_search_canceled",
                || serde_json::json!({"provider": self}),
            );
            return Err(MusicError::ProviderFailed);
        }
        let result = match self {
            Self::Bandcamp => bandcamp::search(query, titles, current),
            Self::Netease => netease::search(query, current),
            Self::Khinsider => khinsider::search(query, titles, current),
            Self::HitmosFm => hitmos::search(self.source(), query, current),
            _ => ytdlp::search(self, query, titles, current),
        };
        search_trace::event("provider_search_finished", || match &result {
            Ok(tracks) => serde_json::json!({
                "provider": self,
                "count": tracks.len(),
                "candidates": tracks.iter().map(search_trace::candidate_fields).collect::<Vec<_>>(),
            }),
            Err(error) => serde_json::json!({"provider": self, "error": error}),
        });
        result
    }

    pub fn source(self) -> MusicProvider {
        match self {
            Self::Youtube | Self::YoutubeMusic | Self::YoutubeMusicAlbum => MusicProvider::Youtube,
            Self::Soundcloud => MusicProvider::Soundcloud,
            Self::HitmosFm => MusicProvider::HitmosFm,
            Self::Bandcamp => MusicProvider::Bandcamp,
            Self::Netease => MusicProvider::Netease,
            Self::Khinsider => MusicProvider::Khinsider,
        }
    }
}

/// Verify a single anonymous YouTube audio source before publishing a manual selection.
pub fn probe_youtube_duration(id: &str) -> Result<u64, MusicError> {
    ytdlp::probe_youtube_duration(id)
}

impl MusicProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Soundcloud => "soundcloud",
            Self::HitmosFm => "hitmos_fm",
            Self::Bandcamp => "bandcamp",
            Self::Netease => "netease",
            Self::Khinsider => "khinsider",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "youtube" => Some(Self::Youtube),
            "soundcloud" => Some(Self::Soundcloud),
            "hitmos_fm" => Some(Self::HitmosFm),
            "bandcamp" => Some(Self::Bandcamp),
            "netease" => Some(Self::Netease),
            "khinsider" => Some(Self::Khinsider),
            _ => None,
        }
    }

    pub fn valid_id(self, id: &str) -> bool {
        match self {
            Self::Youtube => {
                id.len() == 11
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            }
            Self::Bandcamp => bandcamp::valid_id(id),
            Self::Khinsider => khinsider::SongPage::from_key(id).is_some(),
            Self::Netease => {
                id.parse::<u64>().is_ok_and(|id| id > 0)
                    && !id.starts_with('0')
                    && id.bytes().all(|byte| byte.is_ascii_digit())
            }
            Self::Soundcloud | Self::HitmosFm => {
                (1..=20).contains(&id.len())
                    && !id.starts_with('0')
                    && id.bytes().all(|byte| byte.is_ascii_digit())
            }
        }
    }

    pub fn probe(self, external_id: &str) -> Result<(), MusicError> {
        let result = match self {
            Self::Bandcamp => bandcamp::probe(external_id),
            Self::Netease => netease::probe(external_id, false),
            Self::Khinsider => khinsider::inspect_track(
                &khinsider::SongPage::from_key(external_id).ok_or(MusicError::InvalidQuery)?,
            )
            .map(|_| ()),
            Self::HitmosFm => hitmos::probe(self, external_id),
            _ => ytdlp::probe(self, external_id),
        };
        search_trace::event("source_probe", || {
            serde_json::json!({
                "provider": self,
                "external_id": search_trace::source_id(self, external_id),
                "available": result.is_ok(),
                "error": result.as_ref().err(),
            })
        });
        result
    }

    pub fn probe_download(self, external_id: &str) -> Result<(), MusicError> {
        match self {
            Self::Bandcamp => bandcamp::probe_download(external_id),
            Self::Netease => netease::probe(external_id, true),
            _ => self.probe(external_id),
        }
    }

    pub fn prepare_playback(
        self,
        external_id: &str,
        title_hint: &str,
        progress: impl Fn(u64) -> bool,
    ) -> Result<PreparedAudio, MusicError> {
        if !progress(0) {
            return Err(MusicError::ProviderFailed);
        }
        match self {
            Self::HitmosFm => hitmos::prepare(self, external_id, title_hint, None, progress),
            Self::Bandcamp => bandcamp::prepare(external_id, None, progress),
            Self::Netease => netease::prepare(external_id, None, progress),
            Self::Khinsider => khinsider::prepare_track(
                &khinsider::SongPage::from_key(external_id).ok_or(MusicError::InvalidQuery)?,
                None,
                progress,
            ),
            _ => ytdlp::prepare(self, external_id, None, progress),
        }
    }

    pub fn prepare_download(
        self,
        external_id: &str,
        title_hint: &str,
        directory: &std::path::Path,
        progress: impl Fn(u64) -> bool,
    ) -> Result<PreparedAudio, MusicError> {
        search_trace::event(
            "download_started",
            || serde_json::json!({"provider": self, "external_id": search_trace::source_id(self, external_id)}),
        );
        let result = match self {
            Self::Bandcamp => bandcamp::prepare(external_id, Some(directory), progress),
            Self::Netease => netease::prepare(external_id, Some(directory), progress),
            Self::Khinsider => khinsider::prepare_track(
                &khinsider::SongPage::from_key(external_id).ok_or(MusicError::InvalidQuery)?,
                Some(directory),
                progress,
            ),
            Self::HitmosFm => {
                hitmos::prepare(self, external_id, title_hint, Some(directory), progress)
            }
            _ => ytdlp::prepare(self, external_id, Some(directory), progress),
        };
        search_trace::event("download_finished", || {
            serde_json::json!({
                "provider": self,
                "external_id": search_trace::source_id(self, external_id),
                "success": result.is_ok(),
                "error": result.as_ref().err(),
            })
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_provider_serializes_to_stable_diagnostic_names() {
        for (provider, name) in [
            (MusicSearchProvider::Youtube, "youtube"),
            (MusicSearchProvider::YoutubeMusic, "youtube_music"),
            (
                MusicSearchProvider::YoutubeMusicAlbum,
                "youtube_music_album",
            ),
            (MusicSearchProvider::Soundcloud, "soundcloud"),
            (MusicSearchProvider::HitmosFm, "hitmos_fm"),
        ] {
            assert_eq!(serde_json::to_value(provider).unwrap(), name);
            assert_eq!(
                serde_json::from_value::<MusicSearchProvider>(serde_json::json!(name)).unwrap(),
                provider
            );
        }
    }
}
