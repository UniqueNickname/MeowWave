//! One active, cancellable, profile-scoped Windows download.
#![cfg_attr(not(windows), allow(dead_code))]

use serde::Serialize;
use tauri::State;
use uuid::Uuid;

use crate::{audio::AudioError, auth::AuthClient};

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub(crate) use windows::DownloadService;

#[cfg(not(windows))]
#[derive(Default)]
pub(crate) struct DownloadService;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Resolving,
    Downloading,
    Verifying,
    Committing,
    Ready,
    Canceled,
    Failed,
}

#[derive(Clone, Serialize)]
pub(crate) struct DownloadStatus {
    recording_id: Uuid,
    phase: Phase,
    bytes: u64,
    error: Option<AudioError>,
}

#[derive(Serialize)]
pub(crate) struct DownloadItem {
    recording_id: String,
    title: String,
    size_bytes: i64,
    duration_ms: i64,
}

#[tauri::command]
pub(crate) async fn download_start(
    service: State<'_, DownloadService>,
    auth: State<'_, AuthClient>,
    recording_id: Uuid,
) -> Result<(), AudioError> {
    #[cfg(windows)]
    {
        service.start(&auth, recording_id).await
    }
    #[cfg(not(windows))]
    {
        let _ = (service, auth, recording_id);
        Err(AudioError::AudioUnavailable)
    }
}

#[tauri::command]
pub(crate) async fn download_status(
    service: State<'_, DownloadService>,
    auth: State<'_, AuthClient>,
) -> Result<Option<DownloadStatus>, AudioError> {
    #[cfg(windows)]
    {
        service.status(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = (service, auth);
        Ok(None)
    }
}

#[tauri::command]
pub(crate) async fn download_cancel(
    service: State<'_, DownloadService>,
    auth: State<'_, AuthClient>,
    recording_id: Uuid,
) -> Result<bool, AudioError> {
    #[cfg(windows)]
    {
        service.cancel(&auth, recording_id).await
    }
    #[cfg(not(windows))]
    {
        let _ = (service, auth, recording_id);
        Ok(false)
    }
}

#[tauri::command]
pub(crate) async fn download_list(
    auth: State<'_, AuthClient>,
) -> Result<Vec<DownloadItem>, AudioError> {
    #[cfg(windows)]
    {
        windows::list(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = auth;
        Ok(Vec::new())
    }
}

#[cfg(windows)]
pub(crate) use crate::auth::catalog::observations::request_external_action;

#[cfg(not(windows))]
#[tauri::command]
pub(crate) fn request_external_action() -> Result<(), AudioError> {
    Err(AudioError::AudioUnavailable)
}
