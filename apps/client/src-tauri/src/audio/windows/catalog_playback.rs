use crate::library::local_profile::profile_scope;
use std::collections::HashSet;

use tauri::Emitter;

use super::*;
use crate::library::catalog::{
    external::{load_playback_sources, ResolvedSource},
    prefetched_sources, verified_sources,
};

pub(super) fn emit_phase(app: Option<&tauri::AppHandle>, generation: u64, phase: &str) {
    if let Some(app) = app {
        let _ = app.emit_to(
            "main",
            "meowwave-audio-resolution",
            serde_json::json!({ "generation": generation, "phase": phase }),
        );
    }
}

pub(in crate::audio) async fn open_catalog_source(
    service: &AudioService,
    auth: &AuthClient,
    recording: Uuid,
    generation: Option<u64>,
    search_app: Option<&tauri::AppHandle>,
    context: ListeningContext,
) -> Result<Option<AudioSnapshot>, AudioError> {
    let mut current = service.playback_generation();
    let generation = generation.unwrap_or(*current.borrow());
    let launch = PlaybackLaunch {
        generation,
        context,
    };
    let play = async {
        match open_managed(service, auth, recording, Some(generation), context).await {
            Err(AudioError::FileMissing) => {}
            result => return result,
        }
        let mut seen = HashSet::new();
        let mut last_error = AudioError::ExternalSourceMissing;

        let scope = profile_scope(auth)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        if let Some(shared) =
            crate::library::catalog::storage::fetch(auth, recording, i64::MAX as u64, |_| true)
                .await?
        {
            let _lease = crate::library::local_profile::hold_profile_scope(auth, &shared.scope)
                .await
                .map_err(|_| AudioError::AudioProfileUnavailable)?;
            let result = service
                .request(Request::OpenExternal {
                    audio: Arc::new(shared.audio),
                    title: shared.title,
                    generation,
                    target: Some(Target {
                        path: shared.scope.path.clone(),
                        device: shared.scope.device,
                        recording: shared.recording,
                        source: None,
                        context,
                    }),
                })
                .await;
            if matches!(&result, Ok(None))
                || result.as_ref().is_ok_and(|snapshot| {
                    snapshot
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.error.is_none())
                })
            {
                return result;
            }
        }
        // Storage is authoritative when its copy is available. Reuse the last
        // successful external descriptor only if shared playback cannot open.
        let policy = crate::music::provider_policy::effective(
            auth,
            &scope,
            meowwave_native_music::provider_registry::central::SourceOperation::Playback,
        )
        .await;
        if let Some(resolved) = verified_sources::read(&scope, recording)
            .await
            .filter(|source| policy.enabled(source.source.provider))
        {
            seen.insert((
                resolved.source.provider.as_str(),
                resolved.source.external_key.clone(),
            ));
            match try_source(service, auth, resolved, launch, search_app).await {
                Err(error) if retry_source(error) => last_error = error,
                result => return result,
            }
        }
        if let Some(resolved) = prefetched_sources::read(&scope, recording)
            .await
            .filter(|source| policy.enabled(source.source.provider))
        {
            if seen.insert((
                resolved.source.provider.as_str(),
                resolved.source.external_key.clone(),
            )) {
                // A failed probe hint must not prevent a new search on playback.
                match try_source(service, auth, resolved.clone(), launch, search_app).await {
                    Err(error) if retry_source(error) => {
                        prefetched_sources::forget(auth, &resolved).await;
                        last_error = error;
                    }
                    Ok(Some(snapshot)) => {
                        prefetched_sources::forget(auth, &resolved).await;
                        return Ok(Some(snapshot));
                    }
                    result => return result,
                }
            }
        }
        let (mut sources, search) = load_playback_sources(auth, recording)
            .await
            .map_err(|_| AudioError::ExternalAudioUnavailable)?;
        policy.order(&mut sources, |resolved| resolved.source.provider);
        for resolved in sources {
            if !seen.insert((
                resolved.source.provider.as_str(),
                resolved.source.external_key.clone(),
            )) {
                continue;
            }
            match try_source(service, auth, resolved, launch, search_app).await {
                Err(error) if retry_source(error) => last_error = error,
                result => return result,
            }
        }
        if let Some((app, target)) = search_app.zip(search) {
            return catalog_search::open_discovered(
                app, service, auth, target, launch, last_error, seen,
            )
            .await;
        }
        Err(last_error)
    };
    tokio::select! {
        biased;
        _ = current.wait_for(|epoch| *epoch != generation) => Ok(None),
        result = play => result,
    }
}

fn retry_source(error: AudioError) -> bool {
    matches!(
        error,
        AudioError::ExternalAudioUnavailable
            | AudioError::ExternalProviderUnavailable
            | AudioError::ExternalProviderAuthenticationRequired
            | AudioError::AudioFormatUnsupported
            | AudioError::AudioPlaybackFailed
            | AudioError::ExternalSourceMissing
    )
}

async fn try_source(
    service: &AudioService,
    auth: &AuthClient,
    resolved: ResolvedSource,
    launch: PlaybackLaunch,
    app: Option<&tauri::AppHandle>,
) -> Result<Option<AudioSnapshot>, AudioError> {
    emit_phase(app, launch.generation, "opening");
    eprintln!("meowwave: playback: trying saved catalog source");
    let trace = meowwave_native_music::search_trace::SearchTrace::new(
        &resolved.scope.path,
        &resolved.title,
        resolved.artist.as_deref().unwrap_or_default(),
        resolved.duration_ms,
    );
    if let Some(trace) = &trace {
        trace.record(
            "saved_playback_source_attempt",
            serde_json::json!({
                "provider": resolved.source.provider, "external_id": resolved.source.external_key,
            }),
        );
    }
    let result = open_provider_audio(
        service,
        auth,
        resolved.source.clone(),
        resolved.title.clone(),
        resolved.scope.clone(),
        Some(resolved.recording),
        launch,
    )
    .await;
    if let Some(trace) = &trace {
        trace.record("saved_playback_source_result", serde_json::json!({
            "error": result.as_ref().err().copied().or_else(|| result.as_ref().ok().and_then(|snapshot| snapshot.as_ref()).and_then(|snapshot| snapshot.error)),
            "opened": result.as_ref().is_ok_and(|snapshot| snapshot.as_ref().is_some_and(|snapshot| snapshot.error.is_none())),
        }));
    }
    match result? {
        Some(snapshot) => {
            if let Some(error) = snapshot.error {
                return Err(error);
            }
            provider::remember_playable(auth, resolved, snapshot.duration_ms, app).await;
            Ok(Some(snapshot))
        }
        None => Ok(None),
    }
}
