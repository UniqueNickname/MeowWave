use serde::Deserialize;
use serde_json::Value;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};
use crate::auth::Status;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VisibilityChange {
    release_id: String,
    hidden: bool,
}

#[tauri::command]
pub(crate) async fn artist_release_visibility(
    state: State<'_, AuthClient>,
    artist_id: Uuid,
    change: Option<VisibilityChange>,
) -> Result<Value, AuthError> {
    if artist_id.is_nil()
        || change.as_ref().is_some_and(|change| {
            change.release_id.is_empty()
                || change.release_id.len() > 256
                || !change
                    .release_id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        })
    {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if !matches!(session.user.status, Status::Active) {
        return Err(AuthError::AuthForbidden);
    }
    let path = format!("v1/me/artist-discographies/{artist_id}/release-visibility");
    if let Some(change) = change {
        let path = format!("{path}/{}", change.release_id);
        session
            .request_json(&state, &path, 512 * 1024, |url| {
                state
                    .http
                    .put(url)
                    .json(&serde_json::json!({"hidden": change.hidden}))
            })
            .await
    } else {
        session
            .request_json(&state, &path, 512 * 1024, |url| state.http.get(url))
            .await
    }
}
