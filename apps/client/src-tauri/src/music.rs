//! Client-side discovery. No audio or provider credentials go to the server.
use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::{Mutex, Semaphore};

use crate::auth::{catalog::external::profile_scope, AuthClient};

mod discovery_cache;
mod hitmos;
pub(crate) mod source_hints;
mod ytdlp;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MusicProvider {
    Youtube,
    Soundcloud,
    Hitmoz,
    HitmosFm,
}

/// Discovery surfaces are separate from the stable audio-source namespace.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MusicSearchProvider {
    Youtube,
    YoutubeMusic,
    Soundcloud,
    Hitmoz,
    HitmosFm,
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

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ExternalTrack {
    provider: MusicProvider,
    external_id: String,
    title: String,
    channel: Option<String>,
    duration_ms: Option<u64>,
}

pub(crate) struct DiscoveryService {
    search: Mutex<()>,
    direct_probes: Semaphore,
    cache: Mutex<discovery_cache::DiscoveryCache>,
}

impl Default for DiscoveryService {
    fn default() -> Self {
        Self {
            search: Mutex::new(()),
            direct_probes: Semaphore::new(3),
            cache: Mutex::new(discovery_cache::DiscoveryCache::default()),
        }
    }
}

#[cfg(windows)]
pub(crate) struct PreparedAudio {
    pub(crate) path: std::path::PathBuf,
    pub(crate) directory: tempfile::TempDir,
}

impl MusicSearchProvider {
    fn search(self, query: &str) -> Result<Vec<ExternalTrack>, MusicError> {
        match self {
            Self::Hitmoz | Self::HitmosFm => hitmos::search(self.source(), query),
            _ => ytdlp::search(self, query),
        }
    }

    fn source(self) -> MusicProvider {
        match self {
            Self::Youtube | Self::YoutubeMusic => MusicProvider::Youtube,
            Self::Soundcloud => MusicProvider::Soundcloud,
            Self::Hitmoz => MusicProvider::Hitmoz,
            Self::HitmosFm => MusicProvider::HitmosFm,
        }
    }
}

impl MusicProvider {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Soundcloud => "soundcloud",
            Self::Hitmoz => "hitmoz",
            Self::HitmosFm => "hitmos_fm",
        }
    }

    #[cfg(windows)]
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "youtube" => Some(Self::Youtube),
            "soundcloud" => Some(Self::Soundcloud),
            "hitmoz" => Some(Self::Hitmoz),
            "hitmos_fm" => Some(Self::HitmosFm),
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
            Self::Soundcloud | Self::Hitmoz | Self::HitmosFm => {
                (1..=20).contains(&id.len())
                    && !id.starts_with('0')
                    && id.bytes().all(|byte| byte.is_ascii_digit())
            }
        }
    }

    fn probe(self, external_id: &str) -> Result<(), MusicError> {
        match self {
            Self::Hitmoz | Self::HitmosFm => hitmos::probe(self, external_id),
            _ => ytdlp::probe(self, external_id),
        }
    }

    #[cfg(windows)]
    pub(crate) fn prepare(
        self,
        external_id: &str,
        title_hint: &str,
    ) -> Result<PreparedAudio, MusicError> {
        match self {
            Self::Hitmoz | Self::HitmosFm => {
                hitmos::prepare(self, external_id, title_hint, None, |_| true)
            }
            _ => ytdlp::prepare(self, external_id, None, |_| true),
        }
    }

    #[cfg(windows)]
    pub(crate) fn prepare_download(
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

#[tauri::command]
pub(crate) async fn search_music(
    discovery: State<'_, DiscoveryService>,
    auth: State<'_, AuthClient>,
    provider: MusicSearchProvider,
    query: String,
    background: Option<bool>,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let query = query.trim().to_owned();
    if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err(MusicError::InvalidQuery);
    }
    let background = background.unwrap_or(false);
    if background
        && !matches!(
            provider,
            MusicSearchProvider::Hitmoz | MusicSearchProvider::HitmosFm
        )
    {
        return Err(MusicError::InvalidQuery);
    }
    // A speculative direct HTTP request must not occupy the foreground search
    // mutex. Keep the existing provider rate limit and bounded direct lane.
    let _direct = if background {
        Some(
            discovery
                .direct_probes
                .try_acquire()
                .map_err(|_| MusicError::DiscoveryBusy)?,
        )
    } else {
        None
    };
    let _search = if background {
        None
    } else {
        Some(
            discovery
                .search
                .try_lock()
                .map_err(|_| MusicError::DiscoveryBusy)?,
        )
    };
    let scope = profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    if let Some(tracks) = discovery
        .cache
        .lock()
        .await
        .search(&scope, provider, &query)
    {
        return Ok(tracks);
    }
    let worker_query = query.clone();
    let tracks = tauri::async_runtime::spawn_blocking(move || provider.search(&worker_query))
        .await
        .map_err(|_| MusicError::ProviderFailed)??;
    if profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?
        != scope
    {
        return Err(MusicError::AuthRequired);
    }
    discovery
        .cache
        .lock()
        .await
        .remember_search(scope, provider, query, tracks.clone());
    Ok(tracks)
}

#[tauri::command]
pub(crate) async fn check_music_source(
    discovery: State<'_, DiscoveryService>,
    auth: State<'_, AuthClient>,
    provider: MusicProvider,
    external_id: String,
) -> Result<bool, MusicError> {
    if !provider.valid_id(&external_id) {
        return Err(MusicError::InvalidQuery);
    }
    // Direct HTTP probes have a bounded lane of their own; the adapter still
    // enforces its request interval. Keep yt-dlp single-flight.
    let direct = matches!(provider, MusicProvider::Hitmoz | MusicProvider::HitmosFm);
    let _direct = if direct {
        Some(
            discovery
                .direct_probes
                .try_acquire()
                .map_err(|_| MusicError::DiscoveryBusy)?,
        )
    } else {
        None
    };
    let _search = if direct {
        None
    } else {
        Some(
            discovery
                .search
                .try_lock()
                .map_err(|_| MusicError::DiscoveryBusy)?,
        )
    };
    let scope = profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    if discovery
        .cache
        .lock()
        .await
        .available(&scope, provider, &external_id)
    {
        return Ok(true);
    }
    let worker_id = external_id.clone();
    let available = tauri::async_runtime::spawn_blocking(move || provider.probe(&worker_id))
        .await
        .map_err(|_| MusicError::ProviderFailed)?
        .is_ok();
    if profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?
        != scope
    {
        return Err(MusicError::AuthRequired);
    }
    if available {
        discovery
            .cache
            .lock()
            .await
            .remember_available(scope, provider, external_id);
    }
    Ok(available)
}
