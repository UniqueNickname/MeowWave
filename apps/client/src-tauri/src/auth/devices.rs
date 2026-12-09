use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use super::{endpoint, send_empty, send_json, AuthClient, AuthError};

#[derive(Deserialize, Serialize)]
struct Device {
    id: Uuid,
    name: String,
    platform: String,
    last_seen_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revoked_at: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct DevicePage {
    items: Vec<Device>,
    next_cursor: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct AccountDevices {
    current_device_id: Uuid,
    #[serde(flatten)]
    page: DevicePage,
}

#[tauri::command]
pub(crate) async fn auth_devices(
    state: State<'_, AuthClient>,
    cursor: Option<String>,
) -> Result<AccountDevices, AuthError> {
    if cursor.as_ref().is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }

    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let mut url = endpoint(&session.origin, "v1/me/devices")?;
    url.query_pairs_mut().append_pair("limit", "20");
    if let Some(cursor) = cursor {
        url.query_pairs_mut().append_pair("cursor", &cursor);
    }

    let request = |access: &str| state.http.get(url.clone()).bearer_auth(access);
    let result = match send_json(request(&session.access)).await {
        Err(AuthError::AuthSessionExpired) => {
            match session.rotate(&state.http, &state.data_root).await {
                Ok(()) => send_json(request(&session.access)).await,
                Err(error) => Err(error),
            }
        }
        result => result,
    };
    let page = session.handle_auth_result(&state.data_root, result)?;
    Ok(AccountDevices {
        current_device_id: session.device,
        page,
    })
}

#[tauri::command]
pub(crate) async fn auth_revoke_device(
    state: State<'_, AuthClient>,
    device_id: Uuid,
) -> Result<(), AuthError> {
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if device_id == session.device {
        return Err(AuthError::ValidationFailed);
    }
    let url = endpoint(&session.origin, &format!("v1/me/devices/{device_id}"))?;
    let request = |access: &str| state.http.delete(url.clone()).bearer_auth(access);
    let result = match send_empty(request(&session.access)).await {
        Err(AuthError::AuthSessionExpired) => {
            match session.rotate(&state.http, &state.data_root).await {
                Ok(()) => send_empty(request(&session.access)).await,
                Err(error) => Err(error),
            }
        }
        result => result,
    };
    session.handle_auth_result(&state.data_root, result)
}
