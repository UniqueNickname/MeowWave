use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use uuid::Uuid;

use super::AuthClient;

#[cfg(windows)]
mod evidence;
#[cfg(windows)]
mod inventory;
#[cfg(windows)]
mod picker;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Selection {
    Files,
    Folders,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "operation")]
pub(crate) enum Request {
    Pick { selection: Selection },
    Page { id: Uuid, offset: usize },
    Cancel { id: Uuid },
    Evidence { id: Uuid, offset: usize },
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub(crate) enum Response {
    #[cfg(windows)]
    Cancelled,
    #[cfg(windows)]
    Started { id: Uuid },
    #[cfg(windows)]
    Page {
        items: Vec<serde_json::Value>,
        offset: usize,
        total: usize,
        end: Option<meowwave_native_music::local_audio_scan::ScanEnd>,
    },
    #[cfg(windows)]
    Stopped,
    #[cfg(windows)]
    Evidence { items: Vec<evidence::AssetEvidence> },
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) enum Error {
    #[serde(rename = "AUDIO_SCAN_UNAVAILABLE")]
    Unavailable,
    #[cfg(windows)]
    #[serde(rename = "AUDIO_SCAN_BUSY")]
    Busy,
    #[cfg(windows)]
    #[serde(rename = "AUDIO_SCAN_SELECTION_LIMIT")]
    SelectionLimit,
    #[cfg(windows)]
    #[serde(rename = "AUDIO_SCAN_MISSING")]
    Missing,
}

#[derive(Default)]
pub(crate) struct Service {
    #[cfg(windows)]
    current: std::sync::Mutex<Option<std::sync::Arc<inventory::Job>>>,
    #[cfg(windows)]
    picking: std::sync::atomic::AtomicBool,
}

#[tauri::command]
pub(crate) async fn local_audio_scan(
    app: AppHandle,
    auth: State<'_, AuthClient>,
    service: State<'_, Service>,
    request: Request,
) -> Result<Response, Error> {
    #[cfg(windows)]
    {
        service.run(&app, &auth, request).await
    }
    #[cfg(not(windows))]
    {
        let _ = (app, auth, service);
        match request {
            Request::Pick { selection } => {
                let _ = selection;
            }
            Request::Page { id, offset } | Request::Evidence { id, offset } => {
                let _ = (id, offset);
            }
            Request::Cancel { id } => {
                let _ = id;
            }
        }
        Err(Error::Unavailable)
    }
}
