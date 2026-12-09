//! Client-side discovery. No audio or provider credentials go to the server.
use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::Mutex;

use crate::auth::{catalog::external::profile_scope, AuthClient};

pub(crate) mod soundcloud;
mod ytdlp;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MusicProvider {
    Youtube,
    Soundcloud,
}

/// Discovery surfaces are separate from the stable audio-source namespace.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MusicSearchProvider {
    Youtube,
    YoutubeMusic,
    Soundcloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum MusicError {
    ProviderUnavailable,
    ProviderTimeout,
    ProviderFailed,
    InvalidQuery,
    DiscoveryBusy,
    AuthRequired,
}

#[derive(Serialize)]
pub(crate) struct ExternalTrack {
    provider: MusicProvider,
    external_id: String,
    title: String,
    channel: Option<String>,
    duration_ms: Option<u64>,
}

#[derive(Default)]
pub(crate) struct DiscoveryService {
    search: Mutex<()>,
    soundcloud_next: Mutex<Option<std::time::Instant>>,
}

#[cfg(windows)]
pub(crate) struct PreparedAudio {
    pub(crate) path: std::path::PathBuf,
    pub(crate) directory: tempfile::TempDir,
}

impl MusicSearchProvider {
    fn search(self, query: &str) -> Result<Vec<ExternalTrack>, MusicError> {
        ytdlp::search(self, query)
    }

    fn source(self) -> MusicProvider {
        match self {
            Self::Youtube | Self::YoutubeMusic => MusicProvider::Youtube,
            Self::Soundcloud => MusicProvider::Soundcloud,
        }
    }
}

impl MusicProvider {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Soundcloud => "soundcloud",
        }
    }

    #[cfg(windows)]
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "youtube" => Some(Self::Youtube),
            "soundcloud" => Some(Self::Soundcloud),
            _ => None,
        }
    }

    pub(crate) fn valid_id(self, id: &str) -> bool {
        match self {
            Self::Youtube => {
                id.len() == 11
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            }
            Self::Soundcloud => {
                (1..=20).contains(&id.len())
                    && !id.starts_with('0')
                    && id.bytes().all(|byte| byte.is_ascii_digit())
            }
        }
    }

    #[cfg(windows)]
    pub(crate) fn prepare(self, external_id: &str) -> Result<PreparedAudio, MusicError> {
        ytdlp::prepare(self, external_id, None, |_| true)
    }

    #[cfg(windows)]
    pub(crate) fn prepare_download(
        self,
        external_id: &str,
        directory: &std::path::Path,
        progress: impl Fn(u64) -> bool,
    ) -> Result<PreparedAudio, MusicError> {
        ytdlp::prepare(self, external_id, Some(directory), progress)
    }
}

#[tauri::command]
pub(crate) async fn search_music(
    discovery: State<'_, DiscoveryService>,
    auth: State<'_, AuthClient>,
    provider: MusicSearchProvider,
    query: String,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let query = query.trim().to_owned();
    if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err(MusicError::InvalidQuery);
    }
    let _search = discovery
        .search
        .try_lock()
        .map_err(|_| MusicError::DiscoveryBusy)?;
    let scope = profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    let tracks = tauri::async_runtime::spawn_blocking(move || provider.search(&query))
        .await
        .map_err(|_| MusicError::ProviderFailed)??;
    if profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?
        != scope
    {
        return Err(MusicError::AuthRequired);
    }
    Ok(tracks)
}
