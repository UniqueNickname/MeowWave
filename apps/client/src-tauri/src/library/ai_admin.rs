//! A scoped admin transport for AI settings; the webview never receives the
//! bearer credential, and the masked API key stays masked end to end.
use serde_json::Value;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};

const PATH: &str = "v1/admin/ai-settings";
const CHECK: &str = "v1/admin/ai-settings/connection-check";
const LIMIT: usize = 16 * 1024;

#[tauri::command]
pub(crate) async fn ai_admin_read(state: State<'_, AuthClient>) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(&state, PATH, LIMIT, |url| state.http.get(url))
        .await
}

#[tauri::command]
pub(crate) async fn ai_admin_save(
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

/// The check performs a real generation on the server; the webview only
/// relays the verdict.
#[tauri::command]
pub(crate) async fn ai_admin_check(
    state: State<'_, AuthClient>,
    config: Value,
) -> Result<Value, AuthError> {
    let current = state.lock_session().await;
    let mut profile =
        super::api::ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?);
    drop(current);
    profile
        .request(&state, CHECK, LIMIT, |url| {
            state
                .http
                .post(url)
                .timeout(std::time::Duration::from_secs(35))
                .json(&config)
        })
        .await
}
