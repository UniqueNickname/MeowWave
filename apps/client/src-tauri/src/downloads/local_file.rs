//! A single scoped IPC command opens the native picker and imports the selection.
use tauri::{AppHandle, State};
use uuid::Uuid;

use super::DownloadService;
use crate::{audio::AudioError, auth::AuthClient};

#[tauri::command]
pub(crate) async fn download_import_file(
    app: AppHandle,
    service: State<'_, DownloadService>,
    auth: State<'_, AuthClient>,
    recording_id: Option<Uuid>,
    discovery_id: Option<String>,
) -> Result<bool, AudioError> {
    #[cfg(windows)]
    {
        super::windows::local_file::import(
            &app,
            &service,
            &auth,
            recording_id,
            discovery_id.as_deref(),
        )
        .await
    }
    #[cfg(not(windows))]
    {
        let _ = (app, service, auth, recording_id, discovery_id);
        Err(AudioError::AudioUnavailable)
    }
}
