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
    History {
        cursor: Option<String>,
    },
    Tuning {
        change: Option<Value>,
        request_id: Option<Uuid>,
        preview: bool,
    },
    Enqueue {
        change: Value,
        request_id: Uuid,
    },
    Cancel {
        job_id: Uuid,
        request_id: Uuid,
    },
    Retry {
        job_id: Uuid,
        request_id: Uuid,
    },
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
        JobAction::History { cursor } => {
            if cursor.as_ref().is_some_and(|value| value.len() > 1024) {
                return Err(AuthError::ValidationFailed);
            }
            return session
                .request_json(
                    &state,
                    "v1/admin/recommendation-diagnostics/history",
                    64 * 1024,
                    |url| {
                        let request = state.http.get(url);
                        match &cursor {
                            Some(value) => request.query(&[("cursor", value)]),
                            None => request,
                        }
                    },
                )
                .await;
        }
        JobAction::Tuning {
            change,
            request_id,
            preview,
        } => {
            let path = if preview {
                "v1/admin/recommendation-diagnostics/tuning/preview"
            } else {
                "v1/admin/recommendation-diagnostics/tuning"
            };
            if (preview && (change.is_none() || request_id.is_some()))
                || (!preview && change.is_some() != request_id.is_some())
            {
                return Err(AuthError::ValidationFailed);
            }
            return session
                .request_json(&state, path, LIMIT, |url| match &change {
                    Some(change) if preview => state.http.post(url).json(change),
                    Some(change) => state
                        .http
                        .put(url)
                        .header(
                            "Idempotency-Key",
                            request_id.map(|id| id.to_string()).unwrap_or_default(),
                        )
                        .json(change),
                    None => state.http.get(url),
                })
                .await;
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
