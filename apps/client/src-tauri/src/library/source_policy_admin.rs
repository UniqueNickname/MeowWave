//! Source policy transport keeps the account token inside native code.
use meowwave_native_music::provider_registry::central::SourceSnapshot;
use serde_json::Value;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};

const PATH: &str = "v1/admin/source-policy";
const LIMIT: usize = 32 * 1024;

#[tauri::command]
pub(crate) async fn source_policy_admin_read(
    state: State<'_, AuthClient>,
) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(&state, PATH, LIMIT, |url| state.http.get(url))
        .await
}

#[tauri::command]
pub(crate) async fn source_policy_admin_check_mirror(
    state: State<'_, AuthClient>,
    host: String,
) -> Result<Option<u16>, AuthError> {
    source_policy_admin_read(state).await?;
    Ok(meowwave_native_music::hitmos_policy::check(&host)
        .await
        .ok())
}

#[tauri::command]
pub(crate) async fn source_policy_admin_write(
    state: State<'_, AuthClient>,
    change: SourceSnapshot,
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
