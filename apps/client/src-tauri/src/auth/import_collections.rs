use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;

use super::{api::ReadProfile, AuthClient, AuthError};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportInput {
    source: String,
    items: Vec<Value>,
}

#[tauri::command]
pub(crate) async fn import_preview(state: State<'_, AuthClient>, input: ImportInput) -> Result<Value, AuthError> {
    if input.items.is_empty() || input.items.len() > 1000 {
        return Err(AuthError::ValidationFailed);
    }
    let current = state.session.lock().await;
    let mut profile = ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?);
    drop(current);
    let body = json!({"source":input.source,"items":input.items});
    profile.request(&state, "v1/me/imports/preview", 8 * 1024 * 1024, |url| state.http.post(url).json(&body)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfirmInput {
    preview_id: Uuid,
    operation_id: Uuid,
    playlist_id: Uuid,
    title: String,
    resolutions: Vec<Value>,
    skip: Vec<String>,
}

#[tauri::command]
pub(crate) async fn import_confirm(state: State<'_, AuthClient>, input: ConfirmInput) -> Result<Value, AuthError> {
    let current = state.session.lock().await;
    let mut profile = ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?);
    drop(current);
    let path = format!("v1/me/imports/preview/{}/confirm", input.preview_id);
    let body = json!({"playlist":{"id":input.playlist_id,"title":input.title},"resolutions":input.resolutions,"skip":input.skip});
    profile.request(&state, &path, 8 * 1024 * 1024, |url| state.http.post(url).header("Idempotency-Key", input.operation_id.to_string()).json(&body)).await
}
