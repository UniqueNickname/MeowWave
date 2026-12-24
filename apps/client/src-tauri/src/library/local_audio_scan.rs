use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use uuid::Uuid;

use super::AuthClient;

#[cfg(windows)]
pub(crate) mod diagnostics;
#[cfg(windows)]
mod evidence;
#[cfg(windows)]
mod inventory;
#[cfg(windows)]
mod picker;
#[cfg(windows)]
pub(crate) mod queue;
#[cfg(windows)]
mod review;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Selection {
    Files,
    Folders,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "operation")]
pub(crate) enum Request {
    Pick {
        selection: Selection,
    },
    Page {
        id: Uuid,
        offset: usize,
    },
    Cancel {
        id: Uuid,
    },
    Evidence {
        id: Uuid,
        offset: usize,
    },
    Resume,
    #[cfg(windows)]
    Diagnostics {
        id: Uuid,
        #[serde(default)]
        rows: Vec<diagnostics::RowUpdate>,
        phase: Option<diagnostics::Phase>,
    },
    Review {
        id: Uuid,
    },
    ReviewRows {
        id: Uuid,
        indices: Vec<usize>,
    },
    StartImport {
        id: Uuid,
        revision: u32,
        #[serde(default)]
        offer_to_storage: bool,
    },
    ImportStatus {
        id: Option<Uuid>,
    },
    #[cfg(windows)]
    ControlImport {
        id: Uuid,
        revision: i64,
        action: queue::Action,
    },
    #[cfg(windows)]
    ReviewEdit {
        id: Uuid,
        revision: u32,
        edit: review::Edit,
    },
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
    #[cfg(windows)]
    Review {
        rows: Vec<review::RowFlag>,
        draft: review::Draft,
    },
    #[cfg(windows)]
    ReviewRows { items: Vec<serde_json::Value> },
    #[cfg(windows)]
    Diagnostics {
        path: Option<String>,
        failed: bool,
    },
    #[cfg(windows)]
    ImportStatus {
        job: Option<queue::Status>,
        log_path: Option<String>,
    },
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
    #[cfg(windows)]
    #[serde(rename = "AUDIO_REVIEW_CONFLICT")]
    Conflict,
    #[cfg(windows)]
    #[serde(rename = "AUDIO_REVIEW_INVALID")]
    Invalid,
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
            Request::Resume => {}
            Request::StartImport {
                id,
                revision,
                offer_to_storage,
            } => {
                let _ = (id, revision, offer_to_storage);
            }
            Request::ImportStatus { id } => {
                let _ = id;
            }
            Request::Review { id } => {
                let _ = id;
            }
            Request::ReviewRows { id, indices } => {
                let _ = (id, indices);
            }
            Request::Cancel { id } => {
                let _ = id;
            }
        }
        Err(Error::Unavailable)
    }
}
