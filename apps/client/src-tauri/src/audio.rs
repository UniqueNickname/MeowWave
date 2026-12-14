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
    ExternalSourceMissing,
    DownloadBusy,
    DownloadCanceled,
    DownloadInUse,
    DownloadDeleteProtected,
    DownloadIdentityMismatch,
    DownloadDirectoryInvalid,
    DownloadDirectoryNotEmpty,
    AudioFormatUnsupported,
    AudioPlaybackFailed,
    AudioProfileUnavailable,
    AudioLinkStorageUnavailable,
    FileMissing,
    SeekUnsupported,
    #[serde(untagged)]
    DownloadDurationMismatch {
        code: &'static str,
        expected_ms: u64,
        actual_ms: i64,
        tolerance_ms: u64,
    },
}

#[cfg(windows)]
impl AudioError {
    pub(crate) fn stored_download_error(&self) -> String {
        if matches!(self, Self::DownloadDurationMismatch { .. }) {
            serde_json::to_string(self).expect("duration diagnostics are serializable")
        } else {
            crate::downloads::error_code(self)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ListeningContext {
    #[default]
    Track,
    Album {
        id: uuid::Uuid,
    },
    Artist {
        id: uuid::Uuid,
    },
    Liked {
        id: uuid::Uuid,
    },
    Playlist {
        id: uuid::Uuid,
    },
    Radio {
        id: uuid::Uuid,
    },
    Mix {
        id: uuid::Uuid,
    },
    Weekly {
        id: uuid::Uuid,
    },
    Thematic {
        id: uuid::Uuid,
    },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Snapshot,
    Play,
    Pause,
    Seek {
        position_ms: u64,
    },
    Volume {
        value: f64,
    },
    Metadata {
        generation: u64,
        title: String,
        artist: String,
        album: String,
    },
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

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum MediaCommand {
    Next,
    Previous,
}

#[derive(Debug, Serialize)]
pub(crate) struct AudioSnapshot {
    generation: u64,
    title: Option<String>,
    state: PlaybackState,
    position_ms: u64,
    duration_ms: Option<u64>,
    can_seek: bool,
    volume: f64,
    error: Option<AudioError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_command: Option<MediaCommand>,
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
    generation: Option<u64>,
    context: Option<ListeningContext>,
) -> Result<Option<AudioSnapshot>, AudioError> {
    windows::open_external(
        &service,
        &auth,
        provider,
        external_id,
        title,
        generation,
        context.unwrap_or_default(),
    )
    .await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_open_external() -> Result<Option<AudioSnapshot>, AudioError> {
    Err(AudioError::AudioUnavailable)
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn audio_open_catalog_source(
    app: tauri::AppHandle,
    service: tauri::State<'_, AudioService>,
    auth: tauri::State<'_, crate::auth::AuthClient>,
    recording_id: uuid::Uuid,
    generation: Option<u64>,
    search_unregistered: Option<bool>,
    context: Option<ListeningContext>,
) -> Result<Option<AudioSnapshot>, AudioError> {
    windows::open_catalog_source(
        &service,
        &auth,
        recording_id,
        generation,
        search_unregistered.unwrap_or(false).then_some(&app),
        context.unwrap_or_default(),
    )
    .await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_open_catalog_source() -> Result<Option<AudioSnapshot>, AudioError> {
    Err(AudioError::AudioUnavailable)
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn audio_prefetch_catalog_source(
    service: tauri::State<'_, AudioService>,
    auth: tauri::State<'_, crate::auth::AuthClient>,
    recording_id: uuid::Uuid,
    generation: u64,
    allow_search: Option<bool>,
) -> Result<bool, AudioError> {
    windows::prefetch_catalog_source(
        &service,
        &auth,
        recording_id,
        generation,
        allow_search.unwrap_or(true),
    )
    .await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_prefetch_catalog_source() -> Result<bool, AudioError> {
    Err(AudioError::AudioUnavailable)
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn audio_open_managed(
    service: tauri::State<'_, AudioService>,
    auth: tauri::State<'_, crate::auth::AuthClient>,
    recording_id: uuid::Uuid,
    generation: Option<u64>,
    context: Option<ListeningContext>,
) -> Result<Option<AudioSnapshot>, AudioError> {
    windows::open_managed(
        &service,
        &auth,
        recording_id,
        generation,
        context.unwrap_or_default(),
    )
    .await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn audio_open_managed() -> Result<Option<AudioSnapshot>, AudioError> {
    Err(AudioError::AudioUnavailable)
}
