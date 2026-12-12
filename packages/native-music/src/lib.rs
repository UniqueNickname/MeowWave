//! Portable native music source adapters shared by Client and Storage.
use serde::{Deserialize, Serialize};

mod hitmos;
pub mod matching;
mod ytdlp;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicProvider {
    Youtube,
    Soundcloud,
    Hitmoz,
    HitmosFm,
}

/// Discovery surfaces are separate from the stable audio-source namespace.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MusicSearchProvider {
    Youtube,
    YoutubeMusic,
    YoutubeMusicAlbum,
    Soundcloud,
    Hitmoz,
    HitmosFm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MusicError {
    ProviderUnavailable,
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
    pub duration_ms: Option<u64>,
}

pub struct PreparedAudio {
    pub path: std::path::PathBuf,
    pub directory: tempfile::TempDir,
}

impl MusicSearchProvider {
    pub fn search(
        self,
        query: &str,
        current: impl Fn() -> bool,
    ) -> Result<Vec<ExternalTrack>, MusicError> {
        if !current() {
            return Err(MusicError::ProviderFailed);
        }
        match self {
            // Retain the legacy source namespace for existing library records.
            Self::Hitmoz => Err(MusicError::ProviderUnavailable),
            Self::HitmosFm => hitmos::search(self.source(), query, current),
            _ => ytdlp::search(self, query, current),
        }
    }

    pub fn source(self) -> MusicProvider {
        match self {
            Self::Youtube | Self::YoutubeMusic | Self::YoutubeMusicAlbum => MusicProvider::Youtube,
            Self::Soundcloud => MusicProvider::Soundcloud,
            Self::Hitmoz => MusicProvider::Hitmoz,
            Self::HitmosFm => MusicProvider::HitmosFm,
        }
    }
}

impl MusicProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Soundcloud => "soundcloud",
            Self::Hitmoz => "hitmoz",
            Self::HitmosFm => "hitmos_fm",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "youtube" => Some(Self::Youtube),
            "soundcloud" => Some(Self::Soundcloud),
            "hitmoz" => Some(Self::Hitmoz),
            "hitmos_fm" => Some(Self::HitmosFm),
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
            Self::Soundcloud | Self::Hitmoz | Self::HitmosFm => {
                (1..=20).contains(&id.len())
                    && !id.starts_with('0')
                    && id.bytes().all(|byte| byte.is_ascii_digit())
            }
        }
    }

    pub fn probe(self, external_id: &str) -> Result<(), MusicError> {
        match self {
            Self::Hitmoz | Self::HitmosFm => hitmos::probe(self, external_id),
            _ => ytdlp::probe(self, external_id),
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
            Self::Hitmoz | Self::HitmosFm => {
                hitmos::prepare(self, external_id, title_hint, None, progress)
            }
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
        match self {
            Self::Hitmoz | Self::HitmosFm => {
                hitmos::prepare(self, external_id, title_hint, Some(directory), progress)
            }
            _ => ytdlp::prepare(self, external_id, Some(directory), progress),
        }
    }
}
