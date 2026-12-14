use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;

use super::{api::ReadProfile, AuthClient, AuthError};

const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportInput {
    source: String,
    items: Vec<Value>,
}

#[tauri::command]
pub(crate) async fn import_preview(
    state: State<'_, AuthClient>,
    input: ImportInput,
) -> Result<Value, AuthError> {
    if input.items.is_empty() || input.items.len() > 1000 {
        return Err(AuthError::ValidationFailed);
    }
    let current = state.session.lock().await;
    let mut profile = ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?);
    drop(current);
    let body = json!({"source":input.source,"items":input.items});
    profile
        .request(&state, "v1/me/imports/preview", LIMIT, |url| {
            state.http.post(url).json(&body)
        })
        .await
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
    also_like: bool,
}

#[tauri::command]
pub(crate) async fn import_confirm(
    state: State<'_, AuthClient>,
    input: ConfirmInput,
) -> Result<Value, AuthError> {
    if input.title.trim().is_empty()
        || input.title.chars().count() > 200
        || input.resolutions.len() > 1000
        || input.skip.len() > 1000
    {
        return Err(AuthError::ValidationFailed);
    }
    let current = state.session.lock().await;
    let mut profile = ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?);
    drop(current);
    let path = format!("v1/me/imports/preview/{}", input.preview_id);
    let body = json!({
        "playlist":{"id":input.playlist_id,"title":input.title},
        "resolutions":input.resolutions,"skip":input.skip
    });
    let mut result: Value = profile
        .request(&state, &format!("{path}/confirm"), LIMIT, |url| {
            state
                .http
                .post(url)
                .header("Idempotency-Key", input.operation_id.to_string())
                .json(&body)
        })
        .await?;
    if input.also_like {
        let mut failed = Vec::new();
        let items = result["imported"]
            .as_array()
            .ok_or(AuthError::UnexpectedResponse)?;
        for item in items {
            let id = item["recording_id"]
                .as_str()
                .ok_or(AuthError::UnexpectedResponse)?;
            let id = Uuid::parse_str(id).map_err(|_| AuthError::UnexpectedResponse)?;
            let key = Uuid::new_v5(&input.operation_id, id.as_bytes());
            let liked: Result<Value, AuthError> = profile
                .request(&state, &format!("v1/me/likes/{id}"), 64 * 1024, |url| {
                    state
                        .http
                        .put(url)
                        .header("Idempotency-Key", key.to_string())
                        .json(&json!({"active":true,"base_version":0}))
                })
                .await;
            if liked.is_err() {
                failed.push(id);
            }
        }
        result["like_failed"] = json!(failed);
    }
    Ok(result)
}
