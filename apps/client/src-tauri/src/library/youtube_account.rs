//! Verify a YouTube channel through read-only OAuth. Only the channel identity
//! is retained; no provider credentials are exposed to media operations.
use serde::Deserialize;
use serde_json::Value;
use tauri::State;

use super::{AuthClient, AuthError};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Status,
    Connect,
    Cancel,
    Disconnect,
}

#[cfg(windows)]
mod windows;

#[tauri::command]
pub(crate) async fn youtube_account(
    state: State<'_, AuthClient>,
    action: Action,
) -> Result<Value, AuthError> {
    #[cfg(windows)]
    {
        windows::handle(&state, action).await
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        match action {
            Action::Status => {
                Ok(serde_json::json!({"supported":false,"configured":false,"channel":null}))
            }
            _ => Err(AuthError::ServiceUnavailable),
        }
    }
}
