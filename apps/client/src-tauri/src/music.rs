//! Client-side discovery. No audio or provider credentials go to the server.
use meowwave_native_music::provider_registry::{central::SourceOperation, policy::SkipReason};
use std::time::Duration;

#[cfg(windows)]
use tauri::Manager;
use tauri::State;
use tokio::sync::{Mutex, Semaphore};

use crate::{
    auth::AuthClient,
    library::local_profile::{profile_scope, ProfileScope},
};

pub(crate) mod central_policy;
mod discovery_cache;
#[cfg(windows)]
pub(crate) mod provider_policy;
pub(crate) mod source_settings;

const FOREGROUND_WAIT: Duration = Duration::from_secs(35);
pub(crate) mod search_trace;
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
#[allow(clippy::too_many_arguments)] // Keep existing IPC fields backward compatible.
pub(crate) async fn search_music(
    app: tauri::AppHandle,
    discovery: State<'_, DiscoveryService>,
    auth: State<'_, AuthClient>,
    provider: MusicSearchProvider,
    query: String,
    background: Option<bool>,
    playback_generation: Option<u64>,
    trace_track: Option<search_trace::TraceTrack>,
    expected_titles: Option<Vec<String>>,
    operation: Option<SourceOperation>,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let query = query.trim().to_owned();
    if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err(MusicError::InvalidQuery);
    }
    let titles = expected_titles.unwrap_or_default();
    if titles.len() > 7
        || titles.iter().any(|title| {
            !(1..=300).contains(&title.chars().count()) || title.chars().any(char::is_control)
        })
    {
        return Err(MusicError::InvalidQuery);
    }
    let cache_query = if titles.is_empty() {
        query.clone()
    } else {
        serde_json::to_string(&(&query, &titles)).map_err(|_| MusicError::InvalidQuery)?
    };
    let trace = search_trace::for_request(&auth, trace_track.as_ref()).await;
    let background = background.unwrap_or(false);
    if background && provider != MusicSearchProvider::HitmosFm {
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
            tokio::time::timeout(FOREGROUND_WAIT, discovery.search.lock())
                .await
                .map_err(|_| {
                    eprintln!("meowwave: music search/probe wait timed out");
                    if let Some(trace) = &trace {
                        trace.record("search_wait_timeout", serde_json::json!({"provider": provider, "query": meowwave_native_music::search_trace::label(&query, 200)}));
                    }
                    MusicError::DiscoveryBusy
                })?,
        )
    };
    #[cfg(windows)]
    let epoch = app
        .try_state::<crate::audio::AudioService>()
        .map(|service| service.playback_generation());
    #[cfg(not(windows))]
    let _ = app;
    let current = move || {
        #[cfg(windows)]
        if let Some(expected) = playback_generation {
            return epoch
                .as_ref()
                .is_some_and(|epoch| *epoch.borrow() == expected);
        }
        true
    };
    if !current() {
        return Ok(Vec::new());
    }
    let scope = profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    let operation = if background || playback_generation.is_some() {
        Some(SourceOperation::Playback)
    } else {
        operation
    };
    check_admission(&auth, &scope, provider.source(), operation, trace.as_ref()).await?;
    if !current() || profile_scope(&auth).await.ok().as_ref() != Some(&scope) {
        return Ok(Vec::new());
    }
    if let Some(tracks) = discovery
        .cache
        .lock()
        .await
        .search(&scope, provider, &cache_query)
    {
        if !current() {
            return Ok(Vec::new());
        }
        if !background {
            eprintln!(
                "meowwave: search {provider:?}: cached {} candidates",
                tracks.len()
            );
        }
        if let Some(trace) = &trace {
            trace.record("provider_search_cache_hit", serde_json::json!({
                "provider": provider,
                "query": meowwave_native_music::search_trace::label(&query, 200),
                "candidates": tracks.iter().map(meowwave_native_music::search_trace::candidate_fields).collect::<Vec<_>>(),
            }));
        }
        return Ok(tracks);
    }
    if !background {
        eprintln!("meowwave: search {provider:?}: started");
    }
    #[cfg(windows)]
    source_settings::register_profile(&scope);
    let worker_query = query.clone();
    #[cfg(windows)]
    let started = std::time::Instant::now();
    let worker_current = current.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        meowwave_native_music::search_trace::scoped(trace.as_ref(), || {
            provider.search_for(&worker_query, &titles, worker_current)
        })
    })
    .await
    .map_err(|_| MusicError::ProviderFailed)
    .and_then(|result| result)
    .inspect_err(|error| {
        #[cfg(windows)]
        source_settings::note_search_error(&scope, provider.source(), *error);
        eprintln!("meowwave: search {provider:?}: {error:?}");
    });
    #[cfg(windows)]
    {
        use source_settings::statistics::{record, Operation, Outcome};
        let outcome = if !current() {
            Outcome::Canceled
        } else {
            match &result {
                Ok(rows) if rows.is_empty() => Outcome::NoMatch,
                Ok(_) => Outcome::Success,
                Err(error) => Outcome::music(*error),
            }
        };
        record(
            &scope,
            uuid::Uuid::new_v4(),
            provider.source(),
            Operation::Search,
            outcome,
            started,
        );
    }
    let tracks = result?;
    if !current() {
        return Ok(Vec::new());
    }
    if !background {
        eprintln!("meowwave: search {provider:?}: {} candidates", tracks.len());
    }
    if profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?
        != scope
    {
        return Err(MusicError::AuthRequired);
    }
    let mut cache = discovery.cache.lock().await;
    if !current() {
        return Ok(Vec::new());
    }
    cache.remember_search(scope, provider, cache_query, tracks.clone());
    Ok(tracks)
}

async fn check_admission(
    auth: &AuthClient,
    scope: &ProfileScope,
    provider: MusicProvider,
    operation: Option<SourceOperation>,
    trace: Option<&meowwave_native_music::search_trace::SearchTrace>,
) -> Result<(), MusicError> {
    #[cfg(windows)]
    let policy = provider_policy::effective_all(auth, scope).await;
    #[cfg(not(windows))]
    let policy = {
        use meowwave_native_music::provider_registry::policy::DeviceSourcePolicies;
        let snapshot = central_policy::fresh(auth).await;
        if profile_scope(auth).await.ok().as_ref() != Some(scope) {
            return Err(MusicError::AuthRequired);
        }
        DeviceSourcePolicies::default().intersect(&snapshot)
    };
    let denied = match operation {
        _ if matches!(provider, MusicProvider::Flacora | MusicProvider::Monochrome)
            && operation != Some(SourceOperation::Download) =>
        {
            Some(SkipReason::UnsupportedOperation)
        }
        Some(SourceOperation::Playback) => policy
            .playback
            .search_skip(provider, SourceOperation::Playback),
        Some(SourceOperation::Download) => policy
            .download
            .search_skip(provider, SourceOperation::Download),
        Some(_) => Some(SkipReason::UnsupportedOperation),
        // Manual discovery may serve either action. Automatic requests specify one.
        None => policy
            .playback
            .disabled_reason(provider)
            .and(policy.download.disabled_reason(provider)),
    };
    if let Some(reason) = denied {
        if let Some(trace) = trace {
            trace.record(
                "provider_search_skipped",
                serde_json::json!({
                    "provider": provider, "operation": operation, "reason": reason,
                }),
            );
        }
        return Err(MusicError::ProviderUnavailable);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn check_music_source(
    discovery: State<'_, DiscoveryService>,
    auth: State<'_, AuthClient>,
    provider: MusicProvider,
    external_id: String,
    background: Option<bool>,
    trace_track: Option<search_trace::TraceTrack>,
    operation: Option<SourceOperation>,
) -> Result<bool, MusicError> {
    if !provider.valid_id(&external_id) {
        return Err(MusicError::InvalidQuery);
    }
    let trace = search_trace::for_request(&auth, trace_track.as_ref()).await;
    // Direct HTTP probes have a bounded lane of their own; the adapter still
    // enforces its request interval. Keep yt-dlp single-flight.
    let direct = matches!(provider, MusicProvider::HitmosFm | MusicProvider::Bandcamp);
    let _direct = if direct {
        let permit = if background.unwrap_or(false) {
            discovery
                .direct_probes
                .try_acquire()
                .map_err(|_| MusicError::DiscoveryBusy)?
        } else {
            tokio::time::timeout(FOREGROUND_WAIT, discovery.direct_probes.acquire())
                .await
                .map_err(|_| {
                    eprintln!("meowwave: direct audio probe wait timed out");
                    MusicError::DiscoveryBusy
                })?
                .map_err(|_| MusicError::DiscoveryBusy)?
        };
        Some(permit)
    } else {
        None
    };
    let _search = if direct {
        None
    } else {
        Some(
            tokio::time::timeout(FOREGROUND_WAIT, discovery.search.lock())
                .await
                .map_err(|_| {
                    eprintln!("meowwave: music search/probe wait timed out");
                    MusicError::DiscoveryBusy
                })?,
        )
    };
    let scope = profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    let operation = if background.unwrap_or(false) {
        Some(SourceOperation::Playback)
    } else {
        operation
    };
    check_admission(&auth, &scope, provider, operation, trace.as_ref()).await?;
    let check_download = matches!(
        provider,
        MusicProvider::Bandcamp
            | MusicProvider::Netease
            | MusicProvider::Flacora
            | MusicProvider::Monochrome
    ) && operation == Some(SourceOperation::Download);
    if !check_download
        && discovery
            .cache
            .lock()
            .await
            .available(&scope, provider, &external_id)
    {
        if let Some(trace) = &trace {
            trace.record(
                "source_probe_cache_hit",
                serde_json::json!({"provider": provider, "external_id": external_id}),
            );
        }
        return Ok(true);
    }
    let worker_id = external_id.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        meowwave_native_music::search_trace::scoped(trace.as_ref(), || {
            if check_download {
                provider.probe_download(&worker_id)
            } else {
                provider.probe(&worker_id)
            }
        })
    })
    .await
    .map_err(|_| MusicError::ProviderFailed)?;
    let available = result.is_ok();
    if result == Err(MusicError::ProviderAuthenticationRequired) {
        return Err(MusicError::ProviderAuthenticationRequired);
    }
    match result {
        Ok(()) if !background.unwrap_or(false) => {
            eprintln!("meowwave: probe {provider:?}: available");
        }
        Err(error) => eprintln!("meowwave: probe {provider:?}: {error:?}"),
        _ => {}
    }
    if profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?
        != scope
    {
        return Err(MusicError::AuthRequired);
    }
    if available && !check_download {
        discovery
            .cache
            .lock()
            .await
            .remember_available(scope, provider, external_id);
    }
    Ok(available)
}

#[tauri::command]
pub(crate) fn report_music_resolution(
    provider: MusicSearchProvider,
    candidates: u32,
    matched: u32,
    accepted: bool,
) {
    eprintln!(
        "meowwave: resolve {provider:?}: candidates={candidates}, metadata_matches={matched}, accepted={accepted}"
    );
}
