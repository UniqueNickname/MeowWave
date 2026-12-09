//! Client-side discovery. No audio or provider credentials go to the server.
use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::Mutex;

use crate::auth::{local_audio::LocalAudioProfile, AuthClient};

mod youtube;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MusicProvider {
    Youtube,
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
}

#[cfg(windows)]
pub(crate) struct PreparedAudio {
    pub(crate) path: std::path::PathBuf,
    pub(crate) directory: tempfile::TempDir,
}

impl MusicProvider {
    fn search(self, query: &str) -> Result<Vec<ExternalTrack>, MusicError> {
        match self {
            Self::Youtube => youtube::search(query),
        }
    }

    #[cfg(windows)]
    pub(crate) fn prepare(self, external_id: &str) -> Result<PreparedAudio, MusicError> {
        match self {
            Self::Youtube => youtube::prepare(external_id),
        }
    }
}

#[tauri::command]
pub(crate) async fn search_music(
    discovery: State<'_, DiscoveryService>,
    auth: State<'_, AuthClient>,
    provider: MusicProvider,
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
    let profile = LocalAudioProfile::open(&auth, None)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    let path = profile.path.clone();
    let device = profile.device;
    drop(profile);
    let tracks = tauri::async_runtime::spawn_blocking(move || provider.search(&query))
        .await
        .map_err(|_| MusicError::ProviderFailed)??;
    let profile = LocalAudioProfile::open(&auth, Some(&path))
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    if profile.device != device {
        return Err(MusicError::AuthRequired);
    }
    Ok(tracks)
}
