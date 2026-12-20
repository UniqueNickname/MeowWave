//! Main-window IPC. Settings edits stay local. Automatic selection requests fresh operation-specific admission.
use meowwave_native_music::{provider_registry::policy::DeviceSourcePolicies, MusicProvider};
use serde_json::Value;
use tauri::State;

use crate::auth::AuthClient;

#[cfg(windows)]
pub(crate) mod statistics;
#[cfg(windows)]
mod windows;

#[tauri::command]
pub(crate) async fn music_source_settings(
    auth: State<'_, AuthClient>,
    operation: Option<meowwave_native_music::provider_registry::central::SourceOperation>,
) -> Result<Value, &'static str> {
    #[cfg(windows)]
    {
        if let Some(operation) = operation {
            return windows::automatic(&auth, operation).await;
        }
        windows::read(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, operation);
        Err("SOURCE_SETTINGS_UNSUPPORTED")
    }
}

#[tauri::command]
pub(crate) async fn set_music_source_settings(
    auth: State<'_, AuthClient>,
    scope_token: String,
    policy: DeviceSourcePolicies,
) -> Result<Value, &'static str> {
    #[cfg(windows)]
    {
        windows::save(&auth, &scope_token, policy).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, scope_token, policy);
        Err("SOURCE_SETTINGS_UNSUPPORTED")
    }
}

#[tauri::command]
pub(crate) async fn probe_music_source_settings(
    auth: State<'_, AuthClient>,
    scope_token: String,
    provider: MusicProvider,
) -> Result<Value, &'static str> {
    #[cfg(windows)]
    {
        windows::probe(&auth, &scope_token, provider).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, scope_token, provider);
        Err("SOURCE_SETTINGS_UNSUPPORTED")
    }
}

#[cfg(windows)]
pub(super) use windows::{note_search_error, register_profile};

#[tauri::command]
pub(crate) async fn music_source_statistics(
    auth: State<'_, AuthClient>,
    scope_token: String,
) -> Result<Value, &'static str> {
    #[cfg(windows)]
    {
        windows::statistics(&auth, &scope_token).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, scope_token);
        Err("SOURCE_SETTINGS_UNSUPPORTED")
    }
}
