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
