//! Sequential source-only preparation. Never send a native playback request.
use meowwave_native_music::provider_registry::policy::SkipReason;
use std::collections::HashSet;

use crate::library::local_profile::{profile_scope, ProfileScope};
use meowwave_native_music::{
    provider_registry::central::SourceOperation,
    search_trace::{self, SearchTrace},
    source_resolution::{
        new_source, ObservedCandidates, SearchPlan, SearchPolicy, CANDIDATES_PER_QUERY,
    },
};
use tokio::sync::watch;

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
    if storage::has_available(auth, recording).await {
        return Ok(current());
    }
    if crate::storage_delivery::ready_only() {
        return Ok(false);
    }
    let policy =
        crate::music::provider_policy::effective(auth, &scope, SourceOperation::Playback).await;
    if verified_sources::read(&scope, recording)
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
    while !sources.is_empty() && current() {
        let policy =
            crate::music::provider_policy::effective(auth, &scope, SourceOperation::Playback).await;
        policy.order(&mut sources, |resolved| resolved.source.provider);
        if sources.is_empty() || !current() {
            break;
        }
        let resolved = sources.remove(0);
        if resolved.scope != scope {
            continue;
        }
        let trace = SearchTrace::new(
            &scope.path,
            &resolved.title,
            resolved.artist.as_deref().unwrap_or_default(),
            resolved.duration_ms,
        );
        if probe(&epoch, generation, resolved.source.clone(), trace).await? && current() {
            if let Some(target) = target.as_ref().filter(|target| target.scope == scope) {
                prefetched_sources::remember(auth, target, &resolved.source)
                    .await
                    .map_err(|_| AudioError::AudioProfileUnavailable)?;
            }
            return Ok(current());
        }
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
    );
    let trace = SearchTrace::new(&target.scope.path, &title, &artist, Some(duration));
    let prepared = search(auth, &scope, &epoch, generation, &plan, trace).await?;
    let Some(source) = prepared.filter(|_| current()) else {
        eprintln!("meowwave: queue source preparation incomplete: {recording}");
        return Ok(false);
    };
    if profile_scope(auth).await.ok().as_ref() != Some(&scope) || !current() {
        return Ok(false);
    }
    prefetched_sources::remember(auth, &target, &source)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    eprintln!("meowwave: queue source preparation saved: {recording}");
    Ok(current())
}

async fn probe(
    epoch: &watch::Receiver<u64>,
    generation: u64,
    source: SourceInput,
    trace: Option<SearchTrace>,
) -> Result<bool, AudioError> {
    let epoch = epoch.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if *epoch.borrow() != generation {
            return false;
        }
        search_trace::scoped(trace.as_ref(), || {
            source
                .provider
                .probe_while(&source.external_key, || *epoch.borrow() == generation)
                .is_ok()
        })
    })
    .await
    .map_err(|_| AudioError::ExternalAudioUnavailable)
}

async fn search(
    auth: &AuthClient,
    scope: &ProfileScope,
    epoch: &watch::Receiver<u64>,
    generation: u64,
    plan: &SearchPlan,
    trace: Option<SearchTrace>,
) -> Result<Option<SourceInput>, AudioError> {
    let current = || *epoch.borrow() == generation;
    let mut attempted = HashSet::new();
    let mut seen = HashSet::new();
    let mut observed = ObservedCandidates::default();
    let titles = plan.titles();
    while current() {
        let policy =
            crate::music::provider_policy::effective(auth, scope, SourceOperation::Playback).await;
        let Some((provider, query)) = plan.next_permitted_query(&policy, &mut attempted) else {
            plan.trace_skipped(trace.as_ref(), &policy, &attempted, SkipReason::NotPlanned);
            break;
        };
        let worker_epoch = epoch.clone();
        let titles = titles.clone();
        let worker_trace = trace.clone();
        let mut candidates = tauri::async_runtime::spawn_blocking(move || {
            search_trace::scoped(worker_trace.as_ref(), || {
                provider
                    .search_for(&query, &titles, || *worker_epoch.borrow() == generation)
                    .unwrap_or_default()
            })
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
        if !current() {
            return Ok(None);
        }
        observed.retain_new(&mut candidates);
        plan.sort_candidates(&mut candidates);
        for candidate in candidates
            .into_iter()
            .filter(|candidate| plan.matches(candidate))
            .filter(|candidate| new_source(&mut seen, candidate))
            .take(CANDIDATES_PER_QUERY)
        {
            let policy =
                crate::music::provider_policy::effective(auth, scope, SourceOperation::Playback)
                    .await;
            if !current() {
                return Ok(None);
            }
            if !policy.enabled(candidate.provider) {
                continue;
            }
            let source = SourceInput {
                provider: candidate.provider,
                external_key: candidate.external_id,
            };
            if probe(epoch, generation, source.clone(), trace.clone()).await? && current() {
                plan.trace_skipped(
                    trace.as_ref(),
                    &policy,
                    &attempted,
                    SkipReason::SourceSelected,
                );
                return Ok(Some(source));
            }
        }
    }
    Ok(None)
}
