//! A native selection is accepted independently of the active transfer.
pub(crate) mod review;

use serde::Deserialize;
use tauri::{AppHandle, State};
use uuid::Uuid;

use crate::{audio::AudioError, auth::AuthClient};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileImportRequest {
    pub(crate) recording_id: Option<Uuid>,
    pub(crate) discovery_id: Option<String>,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) duration_ms: Option<i64>,
}

#[tauri::command]
pub(crate) async fn download_import_file(
    app: AppHandle,
    auth: State<'_, AuthClient>,
    request: FileImportRequest,
) -> Result<Option<String>, AudioError> {
    #[cfg(windows)]
    {
        super::windows::local_file::enqueue(&app, &auth, request).await
    }
    #[cfg(not(windows))]
    {
        let _ = (app, auth, request);
        Err(AudioError::AudioUnavailable)
    }
}
