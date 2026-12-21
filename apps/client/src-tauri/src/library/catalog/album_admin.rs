//! Route restricted IPC for editing a writable catalog album and its edition.
use serde::Deserialize;
use serde_json::Value;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};

const LIMIT: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AlbumKind {
    Release,
    ReleaseGroup,
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum AlbumAdminRequest {
    Read { kind: AlbumKind, id: Uuid },
    Save { album: Value, request_id: Uuid },
}

#[tauri::command]
pub(crate) async fn catalog_album_admin(
    state: State<'_, AuthClient>,
    request: AlbumAdminRequest,
) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    match request {
        AlbumAdminRequest::Read { kind, id } => {
            let key = match kind {
                AlbumKind::Release => "release",
                AlbumKind::ReleaseGroup => "release_group",
            };
            let path = format!("v1/admin/catalog-mutations/{key}/{id}");
            session
                .request_json(&state, &path, LIMIT, |url| state.http.get(url))
                .await
        }
        AlbumAdminRequest::Save {
            mut album,
            request_id,
        } => {
            let body = album.as_object_mut().ok_or(AuthError::ValidationFailed)?;
            body.insert("operation".into(), Value::String("save_album".into()));
            session
                .request_json(&state, "v1/admin/catalog-mutations", LIMIT, |url| {
                    state
                        .http
                        .post(url)
                        .header("Idempotency-Key", request_id.to_string())
                        .json(&album)
                })
                .await
        }
    }
}
