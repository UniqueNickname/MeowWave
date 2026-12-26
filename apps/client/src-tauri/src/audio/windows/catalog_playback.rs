use crate::library::local_profile::profile_scope;
use tauri::Emitter;

use super::*;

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
    let play = async {
        match open_managed(service, auth, recording, Some(generation), context).await {
            Err(AudioError::FileMissing) => {}
            result => return result,
        }
        let scope = profile_scope(auth)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        emit_phase(search_app, generation, "searching");
        let shared = crate::library::catalog::storage::fetch_playback(auth, recording, &scope)
            .await?
            .ok_or(AudioError::ExternalAudioUnavailable)?;
        emit_phase(search_app, generation, "opening");
        let _lease = crate::library::local_profile::hold_profile_scope(auth, &shared.scope)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        service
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
            .await
    };
    tokio::select! {
        biased;
        _ = current.wait_for(|epoch| *epoch != generation) => Ok(None),
        result = play => result,
    }
}
