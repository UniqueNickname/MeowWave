use super::*;
use crate::audio::journal::SourceRef;
use crate::library::catalog::external::{ResolvedSource, SourceInput};
use crate::library::local_profile::{hold_profile_scope, profile_scope, ProfileScope};
use tauri::{AppHandle, Manager};

// Save the verified identity before returning to the UI. The existing durable
// outbox retries publication after outages; an online client need not wait for
// the next periodic sync tick to share the source with other devices.
pub(super) async fn remember_playable(
    auth: &AuthClient,
    resolved: ResolvedSource,
    observed: Option<u64>,
    app: Option<&AppHandle>,
) {
    use crate::library::catalog::verified_sources;
    if let Err(error) = verified_sources::remember(auth, &resolved, observed).await {
        eprintln!("meowwave: could not remember playable source: {error:?}");
        return;
    }
    if resolved.source.provider == crate::music::MusicProvider::Bandcamp {
        return;
    }
    if let Some(app) = app.cloned() {
        tauri::async_runtime::spawn(async move {
            let auth = app.state::<AuthClient>();
            let _ = verified_sources::publish(&auth, &resolved).await;
        });
    }
}

pub(in crate::audio) async fn open_external(
    service: &AudioService,
    auth: &AuthClient,
    provider: crate::music::MusicProvider,
    external_id: String,
    title: String,
    generation: Option<u64>,
    context: ListeningContext,
) -> Result<Option<AudioSnapshot>, AudioError> {
    if title.trim().is_empty() || title.chars().count() > 300 || title.chars().any(char::is_control)
    {
        return Err(AudioError::ExternalAudioUnavailable);
    }
    let mut current = service.playback_generation();
    let generation = generation.unwrap_or(*current.borrow());
    let play = async {
        let scope = profile_scope(auth)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        let result = open_provider_audio(
            service,
            auth,
            SourceInput {
                provider,
                external_key: external_id.clone(),
            },
            title.clone(),
            scope.clone(),
            None,
            PlaybackLaunch {
                generation,
                context,
            },
        )
        .await;
        if let Some(snapshot) = result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .filter(|snapshot| {
                snapshot.error.is_none() && provider != crate::music::MusicProvider::Bandcamp
            })
        {
            let _ = crate::library::catalog::observations::enqueue(
                auth,
                &scope,
                provider,
                &external_id,
                &title,
                snapshot.duration_ms,
            )
            .await;
        }
        result
    };
    tokio::select! {
        biased;
        _ = current.wait_for(|epoch| *epoch != generation) => Ok(None),
        result = play => result,
    }
}

pub(super) async fn open_provider_audio(
    service: &AudioService,
    auth: &AuthClient,
    source: SourceInput,
    title: String,
    scope: ProfileScope,
    recording: Option<Uuid>,
    launch: PlaybackLaunch,
) -> Result<Option<AudioSnapshot>, AudioError> {
    use crate::music::MusicError;

    let PlaybackLaunch {
        generation,
        context,
    } = launch;

    let current = service.playback_generation();
    if *current.borrow() != generation {
        return Ok(None);
    }
    if profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?
        != scope
    {
        return Err(AudioError::AudioProfileUnavailable);
    }
    let observation = (recording.is_none()
        && source.provider != crate::music::MusicProvider::Bandcamp)
        .then(|| SourceRef {
            provider: source.provider,
            external_key: source.external_key.clone(),
            title: title.clone(),
        });
    let title_hint = title.clone();
    let provider = source.provider;
    if !crate::music::provider_policy::effective(
        auth,
        &scope,
        meowwave_native_music::provider_registry::central::SourceOperation::Playback,
    )
    .await
    .enabled(provider)
    {
        return Err(AudioError::ExternalProviderUnavailable);
    }
    let cached = service.recent_audio.lock().await.get(&scope, &source);
    let audio = if let Some(audio) = cached {
        eprintln!("meowwave: playback {provider:?}: reusing temporary audio");
        audio
    } else {
        eprintln!("meowwave: playback {provider:?}: preparing audio");
        let input = source.clone();
        let prepared = tauri::async_runtime::spawn_blocking(move || {
            let audio =
                input
                    .provider
                    .prepare_playback(&input.external_key, &title_hint, |_| {
                        *current.borrow() == generation
                    })?;
            if let Some(expected) = audio.expected_duration_ms {
                crate::downloads::inspect(&audio.path, expected)
                    .map_err(|_| MusicError::ProviderUnavailable)?;
            }
            Ok::<_, MusicError>(audio)
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?
        .map_err(|error| {
            eprintln!("meowwave: playback {provider:?}: {error:?}");
            match error {
                MusicError::ProviderUnavailable => AudioError::ExternalProviderUnavailable,
                MusicError::YtDlpMissing => AudioError::ExternalYtDlpMissing,
                MusicError::ProviderAuthenticationRequired => {
                    AudioError::ExternalProviderAuthenticationRequired
                }
                _ => AudioError::ExternalAudioUnavailable,
            }
        })?;
        Arc::new(prepared)
    };
    let _lease = hold_profile_scope(auth, &scope)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    // Never wait for a metadata network request before opening audio.
    // Unknown sources journal locally until their canonical ID is confirmed.
    if recording.is_some() {
        crate::library::profile_db::open_database(&scope.path)
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    }
    let target = Some(Target {
        path: scope.path.clone(),
        device: scope.device,
        recording: recording.unwrap_or_else(Uuid::new_v4),
        source: observation,
        context,
    });
    let result = service
        .request(Request::OpenExternal {
            audio: audio.clone(),
            title,
            generation,
            target,
        })
        .await;
    if let Ok(Some(snapshot)) = &result {
        if snapshot.error.is_none() {
            service.recent_audio.lock().await.put(&scope, source, audio);
        } else {
            service.recent_audio.lock().await.remove(&scope, &source);
        }
    } else if result.is_err() {
        service.recent_audio.lock().await.remove(&scope, &source);
    }
    match &result {
        Err(error) => eprintln!("meowwave: playback {provider:?}: {error:?}"),
        Ok(Some(snapshot)) if snapshot.error.is_some() => {
            eprintln!("meowwave: playback {provider:?}: {:?}", snapshot.error);
        }
        _ => {}
    }
    result
}

pub(in crate::audio) async fn open_external_preview(
    service: &AudioService,
    auth: &AuthClient,
    provider: crate::music::MusicProvider,
    external_id: String,
    source_title: String,
    generation: Option<u64>,
    preview: crate::audio::PreviewPlayback,
) -> Result<Option<AudioSnapshot>, AudioError> {
    if provider != crate::music::MusicProvider::Youtube
        || !provider.valid_id(&external_id)
        || preview.actual_ms > 1_200_000
        || !meowwave_native_music::source_assessment::reviewable_duration(
            preview.expected_ms,
            preview.actual_ms,
        )
        || preview.title.trim().is_empty()
        || preview.title.chars().count() > 300
        || preview.title.chars().any(char::is_control)
    {
        return Err(AudioError::ExternalSourceMissing);
    }
    let mut current = service.playback_generation();
    let generation = generation.unwrap_or(*current.borrow());
    let play = async {
        let scope = profile_scope(auth)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        open_preview(
            service,
            auth,
            crate::music::ExternalTrack {
                provider,
                external_id,
                title: source_title,
                channel: None,
                artists: Vec::new(),
                duration_ms: Some(preview.actual_ms),
            },
            preview.title,
            scope,
            PlaybackLaunch {
                generation,
                context: ListeningContext::default(),
            },
            preview.expected_ms,
        )
        .await
    };
    tokio::select! {
        biased;
        _ = current.wait_for(|epoch| *epoch != generation) => Ok(None),
        result = play => result,
    }
}

// An uncertain candidate may be auditioned, but must never become a verified
// source, discovery observation, managed download or canonical journal entry.
pub(super) async fn open_preview(
    service: &AudioService,
    auth: &AuthClient,
    candidate: crate::music::ExternalTrack,
    title: String,
    scope: ProfileScope,
    launch: PlaybackLaunch,
    expected: u64,
) -> Result<Option<AudioSnapshot>, AudioError> {
    let current = service.playback_generation();
    let generation = launch.generation;
    if *current.borrow() != generation {
        return Ok(None);
    }
    if profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?
        != scope
    {
        return Err(AudioError::AudioProfileUnavailable);
    }
    let title_hint = title.clone();
    if !crate::music::provider_policy::effective(
        auth,
        &scope,
        meowwave_native_music::provider_registry::central::SourceOperation::Playback,
    )
    .await
    .enabled(candidate.provider)
    {
        return Err(AudioError::ExternalProviderUnavailable);
    }
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        let active = || *current.borrow() == generation;
        let mut audio =
            candidate
                .provider
                .prepare_playback(&candidate.external_id, &title_hint, |_| active())?;
        if let Some(actual) = candidate.duration_ms {
            super::preview_audio::trim_edges(&mut audio, actual, expected, active);
        }
        Ok::<_, crate::music::MusicError>(audio)
    })
    .await
    .map_err(|_| AudioError::ExternalAudioUnavailable)?
    .map_err(|error| match error {
        crate::music::MusicError::ProviderUnavailable => AudioError::ExternalProviderUnavailable,
        crate::music::MusicError::YtDlpMissing => AudioError::ExternalYtDlpMissing,
        crate::music::MusicError::ProviderAuthenticationRequired => {
            AudioError::ExternalProviderAuthenticationRequired
        }
        _ => AudioError::ExternalAudioUnavailable,
    })?;
    let _lease = hold_profile_scope(auth, &scope)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    service
        .request(Request::OpenExternal {
            audio: Arc::new(prepared),
            title,
            generation,
            target: None,
        })
        .await
}
