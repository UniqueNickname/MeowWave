use super::*;
use crate::library::catalog::{
    external::SourceInput,
    storage::external::{exact_source_audio, materialize_source},
};
use crate::library::local_profile::{hold_profile_scope, profile_scope, ProfileScope};

#[allow(clippy::too_many_arguments)]
pub(in crate::audio) async fn open_external(
    service: &AudioService,
    auth: &AuthClient,
    provider: crate::music::MusicProvider,
    external_id: String,
    title: String,
    duration_ms: Option<u64>,
    generation: Option<u64>,
    context: ListeningContext,
) -> Result<Option<AudioSnapshot>, AudioError> {
    let mut current = service.playback_generation();
    let generation = generation.unwrap_or(*current.borrow());
    let play = async {
        let scope = profile_scope(auth)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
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
        let source = SourceInput {
            provider,
            external_key: external_id.clone(),
        };
        let source_title = title.clone();
        let recording = materialize_source(auth, &scope, &source, &title, duration_ms).await?;
        if profile_scope(auth).await.ok().as_ref() != Some(&scope) {
            return Err(AudioError::AudioProfileUnavailable);
        }
        match open_managed(service, auth, recording, Some(generation), context).await {
            Err(AudioError::FileMissing) => {}
            result => return result,
        }
        let shared = crate::library::catalog::storage::fetch_playback(auth, recording, &scope)
            .await?
            .ok_or(AudioError::ExternalAudioUnavailable)?;
        let lease = hold_profile_scope(auth, &shared.scope)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        let result = service
            .request(Request::OpenExternal {
                audio: Arc::new(shared.audio),
                title,
                generation,
                target: Some(Target {
                    path: scope.path.clone(),
                    device: scope.device,
                    recording: shared.recording,
                    source: None,
                    context,
                }),
            })
            .await;
        drop(lease);
        if let Some(snapshot) = result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .filter(|s| s.error.is_none())
        {
            let _ = crate::library::catalog::observations::enqueue(
                auth,
                &scope,
                provider,
                &external_id,
                &source_title,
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
            generation,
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

// An uncertain candidate may be auditioned through its own provider identity,
// never asserted as the source for the intended recording or journal entry.
async fn open_preview(
    service: &AudioService,
    auth: &AuthClient,
    candidate: crate::music::ExternalTrack,
    title: String,
    scope: ProfileScope,
    generation: u64,
    expected: u64,
) -> Result<Option<AudioSnapshot>, AudioError> {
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
    let actual = candidate
        .duration_ms
        .ok_or(AudioError::ExternalSourceMissing)?;
    let shared = exact_source_audio(
        auth,
        &scope,
        candidate.provider,
        &candidate.external_id,
        &candidate.title,
        actual,
    )
    .await?;
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        let active = || *current.borrow() == generation;
        let mut audio = shared.audio;
        super::preview_audio::trim_edges(&mut audio, actual, expected, active);
        audio
    })
    .await
    .map_err(|_| AudioError::ExternalAudioUnavailable)?;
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
