#![cfg_attr(not(windows), allow(dead_code))]

use serde::{Deserialize, Serialize};

#[cfg(windows)]
mod journal;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::AudioService;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AudioError {
    AudioUnavailable,
    ExternalProviderUnavailable,
    ExternalAudioUnavailable,
    ExternalPermissionRequired,
    ExternalSourceMissing,
    DownloadBusy,
    DownloadCanceled,
    DownloadIdentityMismatch,
    AudioFormatUnsupported,
    AudioPlaybackFailed,
    AudioProfileUnavailable,
    AudioLinkStorageUnavailable,
    FileMissing,
    SeekUnsupported,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Snapshot,
    Play,
    Pause,
    Seek { position_ms: u64 },
    Volume { value: f64 },
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PlaybackState {
    Idle,
    Loading,
    Playing,
    Paused,
    Ended,
    Error,
}

#[derive(Debug, Serialize)]
pub(crate) struct AudioSnapshot {
    title: Option<String>,
    state: PlaybackState,
    position_ms: u64,
    duration_ms: Option<u64>,
    can_seek: bool,
    volume: f64,
    error: Option<AudioError>,
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_open() -> Result<Option<AudioSnapshot>, AudioError> {
    Err(AudioError::AudioUnavailable)
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn audio_open(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AudioService>,
    auth: tauri::State<'_, crate::auth::AuthClient>,
    recording_id: Option<uuid::Uuid>,
) -> Result<Option<AudioSnapshot>, AudioError> {
    windows::open(window, &service, &auth, recording_id).await
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn audio_control(
    service: tauri::State<'_, AudioService>,
    action: Action,
) -> Result<AudioSnapshot, AudioError> {
    service.control(action).await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_control(action: Action) -> Result<AudioSnapshot, AudioError> {
    let _ = action;
    Err(AudioError::AudioUnavailable)
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn audio_open_external(
    service: tauri::State<'_, AudioService>,
    auth: tauri::State<'_, crate::auth::AuthClient>,
    provider: crate::music::MusicProvider,
    external_id: String,
    title: String,
    authorized: bool,
) -> Result<Option<AudioSnapshot>, AudioError> {
    if !authorized {
        return Err(AudioError::ExternalPermissionRequired);
    }
    windows::open_external(&service, &auth, provider, external_id, title).await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_open_external() -> Result<Option<AudioSnapshot>, AudioError> {
    Err(AudioError::AudioUnavailable)
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn audio_open_catalog_source(
    service: tauri::State<'_, AudioService>,
    auth: tauri::State<'_, crate::auth::AuthClient>,
    recording_id: uuid::Uuid,
    authorized: bool,
) -> Result<Option<AudioSnapshot>, AudioError> {
    if !authorized {
        return Err(AudioError::ExternalPermissionRequired);
    }
    windows::open_catalog_source(&service, &auth, recording_id).await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_open_catalog_source() -> Result<Option<AudioSnapshot>, AudioError> {
    Err(AudioError::AudioUnavailable)
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn audio_open_managed(
    service: tauri::State<'_, AudioService>,
    auth: tauri::State<'_, crate::auth::AuthClient>,
    recording_id: uuid::Uuid,
) -> Result<Option<AudioSnapshot>, AudioError> {
    windows::open_managed(&service, &auth, recording_id).await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_open_managed() -> Result<Option<AudioSnapshot>, AudioError> {
    Err(AudioError::AudioUnavailable)
}
