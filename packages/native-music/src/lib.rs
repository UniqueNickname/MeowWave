//! Portable native music source adapters shared by Client and Storage.
use serde::{Deserialize, Serialize};

pub mod artwork_upload;
pub mod audio_provenance;
pub mod audio_quality;
pub mod bandcamp;
pub mod bandcamp_artwork;
pub mod discovery_id;
pub mod download_artwork;
mod flacora;
mod hitmos;
pub mod hitmos_policy;
pub mod khinsider;
pub mod local_audio_scan;
pub mod lyrics;
pub mod matching;
pub mod media_layout;
mod monochrome;
pub use monochrome::{exchange_challenge, set_challenge, set_session};
pub mod monochrome_artwork;
mod netease;
pub mod netease_artwork;
pub mod provider_registry;
mod retry_after;
pub mod search_trace;
pub mod source_assessment;
pub mod source_resolution;
pub mod source_statistics;
mod transport;
mod ytdlp;

#[cfg(test)]
mod source_flow_tests;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicProvider {
    Youtube,
    Soundcloud,
    HitmosFm,
    Bandcamp,
    Netease,
    Flacora,
    Monochrome,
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
    Flacora,
    Monochrome,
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
            Self::Flacora => flacora::search(query, titles, &current),
            Self::Monochrome => monochrome::search(query, titles, &current),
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
            Self::Flacora => MusicProvider::Flacora,
            Self::Monochrome => MusicProvider::Monochrome,
        }
    }
}

/// Verify a single anonymous YouTube audio source before publishing a manual selection.
pub fn probe_youtube_duration(id: &str) -> Result<u64, MusicError> {
    ytdlp::probe_youtube_duration(id)
}

/// Diagnostics: whether the local Flacora extension configuration is usable.
pub fn flacora_configured() -> bool {
    flacora::configured()
}

impl MusicProvider {
    pub fn download_quality_rank(self, id: &str) -> u64 {
        if self == Self::Flacora {
            flacora::quality(id)
        } else {
            0
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Soundcloud => "soundcloud",
            Self::HitmosFm => "hitmos_fm",
            Self::Bandcamp => "bandcamp",
            Self::Netease => "netease",
            Self::Flacora => "flacora",
            Self::Monochrome => "monochrome",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "youtube" => Some(Self::Youtube),
            "soundcloud" => Some(Self::Soundcloud),
            "hitmos_fm" => Some(Self::HitmosFm),
            "bandcamp" => Some(Self::Bandcamp),
            "netease" => Some(Self::Netease),
            "flacora" => Some(Self::Flacora),
            "monochrome" => Some(Self::Monochrome),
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
            Self::Flacora => flacora::valid_id(id),
            Self::Monochrome => monochrome::valid_id(id),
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
        self.probe_while(external_id, || true)
    }

    /// Stop a speculative probe before a new request or when its queue changes.
    pub fn probe_while(
        self,
        external_id: &str,
        current: impl Fn() -> bool,
    ) -> Result<(), MusicError> {
        if !current() {
            return Err(MusicError::ProviderFailed);
        }
        let result = match self {
            Self::Bandcamp => bandcamp::probe(external_id, &current),
            Self::Flacora => Err(MusicError::ProviderUnavailable),
            Self::Monochrome => monochrome::probe_download(external_id),
            Self::Netease => netease::probe(external_id, false, &current),
            Self::HitmosFm => hitmos::probe(self, external_id, &current),
            _ => ytdlp::probe(self, external_id, &current),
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
            Self::Flacora => flacora::probe_download(external_id),
            Self::Monochrome => monochrome::probe_download(external_id),
            Self::Netease => netease::probe(external_id, true, &|| true),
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
            Self::Flacora => Err(MusicError::ProviderUnavailable),
            Self::Monochrome => Err(MusicError::ProviderUnavailable),
            Self::Netease => netease::prepare(external_id, None, progress),
            _ => ytdlp::prepare(self, external_id, None, progress),
        }
    }

    /// Storage may open the supplied source; Flacora rediscovers a cold cache
    /// by an "artist title" hint, other adapters need only the descriptor.
    pub fn prepare_exact_download(
        self,
        external_id: &str,
        title_hint: &str,
        directory: &std::path::Path,
        progress: impl Fn(u64) -> bool,
    ) -> Result<PreparedAudio, MusicError> {
        self.prepare_download(external_id, title_hint, directory, progress)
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
            Self::Flacora => flacora::prepare(external_id, title_hint, directory, progress),
            Self::Monochrome => monochrome::prepare(external_id, directory, progress),
            Self::Netease => netease::prepare(external_id, Some(directory), progress),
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
