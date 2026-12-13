//! Sequential source-only preparation. Never send a native playback request.
use super::{AudioError, AudioService, AuthClient, Uuid};
use crate::auth::catalog::{
    external::{load_playback_sources, profile_scope},
    prefetched_sources, storage, verified_sources,
};

static LANE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(in crate::audio) async fn prefetch_catalog_source(
    service: &AudioService,
    auth: &AuthClient,
    recording: Uuid,
    generation: u64,
) -> Result<bool, AudioError> {
    let scope = profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let _lane = LANE.lock().await;
    let epoch = service.playback_generation();
    let current = || *epoch.borrow() == generation;
    if !current() || profile_scope(auth).await.ok().as_ref() != Some(&scope) {
        return Ok(false);
    }
    if storage::has_available(auth, recording).await
        || verified_sources::read(&scope, recording).await.is_some()
        || prefetched_sources::read(&scope, recording).await.is_some()
    {
        return Ok(current());
    }
    if !current() {
        return Ok(false);
    }
    let (sources, target) = load_playback_sources(auth, recording)
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    if !current() || profile_scope(auth).await.ok().as_ref() != Some(&scope) {
        return Ok(false);
    }
    if !sources.is_empty() {
        return Ok(true);
    }
    let Some(target) = target.filter(|target| target.scope == scope) else {
        return Ok(false);
    };
    let (artist, title, duration) = (
        target.artist.clone(),
        target.title.clone(),
        target.duration_ms,
    );
    let worker_epoch = epoch.clone();
    let candidate = tauri::async_runtime::spawn_blocking(move || {
        meowwave_native_music::source_resolution::find_source(
            &artist,
            &title,
            duration,
            || *worker_epoch.borrow() == generation,
        )
    })
    .await
    .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    let Some(candidate) = candidate.filter(|_| current()) else {
        return Ok(false);
    };
    prefetched_sources::remember(auth, &target, &candidate)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    Ok(current())
}
