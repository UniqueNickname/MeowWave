//! A scoped admin transport; the webview never receives the bearer credential.
use serde_json::Value;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};

const PATH: &str = "v1/admin/recommendation-settings";
const LIMIT: usize = 16 * 1024;

#[tauri::command]
pub(crate) async fn recommendation_admin_read(
    state: State<'_, AuthClient>,
) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(&state, PATH, LIMIT, |url| state.http.get(url))
        .await
}

#[tauri::command]
pub(crate) async fn recommendation_admin_save(
    state: State<'_, AuthClient>,
    change: Value,
    request_id: Uuid,
) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let key = request_id.to_string();
    session
        .request_json(&state, PATH, LIMIT, |url| {
            state
                .http
                .put(url)
                .header("Idempotency-Key", &key)
                .json(&change)
        })
        .await
}

#[derive(serde::Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum JobAction {
    List,
    Enqueue { change: Value, request_id: Uuid },
    Cancel { job_id: Uuid, request_id: Uuid },
    Retry { job_id: Uuid, request_id: Uuid },
}

#[tauri::command]
pub(crate) async fn recommendation_admin_jobs(
    state: State<'_, AuthClient>,
    action: JobAction,
) -> Result<Value, AuthError> {
    const JOBS: &str = "v1/admin/recommendation-jobs";
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let (path, key, change) = match action {
        JobAction::List => {
            return session
                .request_json(&state, JOBS, 128 * 1024, |url| state.http.get(url))
                .await
        }
        JobAction::Enqueue { change, request_id } => (JOBS.to_owned(), request_id, Some(change)),
        JobAction::Cancel { job_id, request_id } => {
            (format!("{JOBS}/{job_id}/cancel"), request_id, None)
        }
        JobAction::Retry { job_id, request_id } => {
            (format!("{JOBS}/{job_id}/retry"), request_id, None)
        }
    };
    session
        .request_json(&state, &path, 128 * 1024, |url| {
            let request = state
                .http
                .post(url)
                .header("Idempotency-Key", key.to_string());
            match &change {
                Some(change) => request.json(change),
                None => request,
            }
        })
        .await
}
