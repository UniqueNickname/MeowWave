//! Sequential source-only preparation. Never send a native playback request.
use crate::library::local_profile::profile_scope;
use meowwave_native_music::source_resolution::{find_source_with_plan, SearchPlan, SearchPolicy};

use super::{AudioError, AudioService, AuthClient, Uuid};
use crate::library::catalog::{
    external::{load_playback_sources, SourceInput},
    prefetched_sources, storage, verified_sources,
};

static LANE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(in crate::audio) async fn prefetch_catalog_source(
    service: &AudioService,
    auth: &AuthClient,
    recording: Uuid,
    generation: u64,
    allow_search: bool,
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
    // The webview inventory can be stale or contain a pre-redirect ID.
    // Verify the actual managed file without opening the audio engine.
    {
        let _picker = service.picker.lock().await;
        if !current() {
            return Ok(false);
        }
        let mut profile =
            crate::library::local_audio::LocalAudioProfile::open(auth, Some(&scope.path)).await?;
        if profile.device != scope.device {
            return Ok(false);
        }
        if profile
            .verified_managed_for_playback(recording)
            .await?
            .is_some()
        {
            return Ok(current());
        }
    }
    let policy = crate::music::provider_policy::effective(
        auth,
        &scope,
        meowwave_native_music::provider_registry::central::SourceOperation::Playback,
    )
    .await;
    if storage::has_available(auth, recording).await
        || verified_sources::read(&scope, recording)
            .await
            .is_some_and(|source| policy.enabled(source.source.provider))
        || prefetched_sources::read(&scope, recording)
            .await
            .is_some_and(|source| policy.enabled(source.source.provider))
    {
        return Ok(current());
    }
    if !current() {
        return Ok(false);
    }
    let (mut sources, target) = load_playback_sources(auth, recording)
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    if !current() || profile_scope(auth).await.ok().as_ref() != Some(&scope) {
        return Ok(false);
    }
    // A catalog descriptor is not proof of availability. Probe known sources
    // before searching, so stale entries cannot suppress queue preparation.
    policy.order(&mut sources, |resolved| resolved.source.provider);
    let worker_epoch = epoch.clone();
    let available = tauri::async_runtime::spawn_blocking(move || {
        sources.into_iter().find(|resolved| {
            if *worker_epoch.borrow() != generation {
                return false;
            }
            let trace = meowwave_native_music::search_trace::SearchTrace::new(
                &resolved.scope.path,
                &resolved.title,
                resolved.artist.as_deref().unwrap_or_default(),
                resolved.duration_ms,
            );
            meowwave_native_music::search_trace::scoped(trace.as_ref(), || {
                resolved
                    .source
                    .provider
                    .probe(&resolved.source.external_key)
                    .is_ok()
            })
        })
    })
    .await
    .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    if !current() {
        return Ok(false);
    }
    if let Some(resolved) = available {
        if let Some(target) = target.as_ref().filter(|target| target.scope == scope) {
            prefetched_sources::remember(auth, target, &resolved.source)
                .await
                .map_err(|_| AudioError::AudioProfileUnavailable)?;
        }
        eprintln!("meowwave: queue source preparation verified: {recording}");
        return Ok(current());
    }
    if !allow_search {
        return Ok(false);
    }
    let Some(target) = target.filter(|target| target.scope == scope) else {
        return Ok(false);
    };
    eprintln!("meowwave: queue source preparation started: {recording}");
    let (artist, title, duration) = (
        target.artist.clone(),
        target.title.clone(),
        target.duration_ms,
    );
    let aliases = crate::library::catalog::metadata::playback_aliases(auth, &target)
        .await
        .unwrap_or_default();
    if !current() || profile_scope(auth).await.ok().as_ref() != Some(&scope) {
        return Ok(false);
    }
    let plan = SearchPlan::new(
        &artist,
        &title,
        duration,
        aliases
            .iter()
            .map(|alias| (alias.artist.clone(), alias.title.clone())),
        aliases.iter().find_map(|alias| alias.album_query()),
        SearchPolicy::Prefetch,
    )
    .with_provider_policy(&policy);
    let worker_epoch = epoch.clone();
    let trace = meowwave_native_music::search_trace::SearchTrace::new(
        &target.scope.path,
        &title,
        &artist,
        Some(duration),
    );
    let candidate = tauri::async_runtime::spawn_blocking(move || {
        meowwave_native_music::search_trace::scoped(trace.as_ref(), || {
            find_source_with_plan(&plan, || *worker_epoch.borrow() == generation)
        })
    })
    .await
    .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    let Some(candidate) = candidate.filter(|_| current()) else {
        eprintln!("meowwave: queue source preparation incomplete: {recording}");
        return Ok(false);
    };
    if profile_scope(auth).await.ok().as_ref() != Some(&scope) || !current() {
        return Ok(false);
    }
    let source = SourceInput {
        provider: candidate.provider,
        external_key: candidate.external_id,
    };
    prefetched_sources::remember(auth, &target, &source)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    eprintln!("meowwave: queue source preparation saved: {recording}");
    Ok(current())
}
