//! Restricted routes for the administrative recording form and its preview.
use serde::Deserialize;
use serde_json::Value;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};

const LIMIT: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum RecordingAdminRequest {
    Read { id: Uuid },
    Preview { draft: Value },
    Save { draft: Value, request_id: Uuid },
}

#[tauri::command]
pub(crate) async fn catalog_recording_admin(
    state: State<'_, AuthClient>,
    request: RecordingAdminRequest,
) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    match request {
        RecordingAdminRequest::Read { id } => {
            let path = format!("v1/admin/catalog-mutations/recording/{id}");
            session
                .request_json(&state, &path, LIMIT, |url| state.http.get(url))
                .await
        }
        RecordingAdminRequest::Preview { draft } => {
            session
                .request_json(
                    &state,
                    "v1/admin/catalog-mutations/recording-preview",
                    LIMIT,
                    |url| state.http.post(url).json(&draft),
                )
                .await
        }
        RecordingAdminRequest::Save {
            mut draft,
            request_id,
        } => {
            let body = draft.as_object_mut().ok_or(AuthError::ValidationFailed)?;
            body.insert("operation".into(), Value::String("save_recording".into()));
            session
                .request_json(&state, "v1/admin/catalog-mutations", LIMIT, |url| {
                    state
                        .http
                        .post(url)
                        .header("Idempotency-Key", request_id.to_string())
                        .json(&draft)
                })
                .await
        }
    }
}
