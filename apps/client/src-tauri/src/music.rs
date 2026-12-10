//! Client-side discovery. No audio or provider credentials go to the server.
use tauri::State;
use tokio::sync::{Mutex, Semaphore};

use crate::auth::{catalog::external::profile_scope, AuthClient};

mod discovery_cache;
pub(crate) mod source_hints;

#[cfg(windows)]
pub(crate) use meowwave_native_music::PreparedAudio;
pub(crate) use meowwave_native_music::{
    ExternalTrack, MusicError, MusicProvider, MusicSearchProvider,
};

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
