//! Typed offline-download controls; native WorkManager and the Rust account
//! service own queue scheduling, network authorization and file IO.
use crate::android_account_core::downloads::DownloadControl;
use serde_json::{json, Value};
use tauri::{plugin::PluginHandle, Manager, State, Wry};

pub(super) struct AndroidDownloads(PluginHandle<Wry>);

pub(super) fn plugin() -> tauri::plugin::TauriPlugin<Wry> {
    tauri::plugin::Builder::new("android-downloads")
        .setup(|app, api| {
            let handle =
                api.register_android_plugin("app.meowwave.client", "AndroidDownloadPlugin")?;
            app.manage(AndroidDownloads(handle));
            Ok(())
        })
        .build()
}

#[tauri::command]
pub(super) async fn android_download_control(
    state: State<'_, AndroidDownloads>,
    command: DownloadControl,
) -> Result<Value, String> {
    let handle = state.0.clone();
    let value: Value = tauri::async_runtime::spawn_blocking(move || {
        handle.run_mobile_plugin("downloadControl", json!(command))
    })
    .await
    .map_err(|_| "DOWNLOAD_UNAVAILABLE".to_owned())?
    .map_err(|_| "DOWNLOAD_UNAVAILABLE".to_owned())?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(error.to_owned());
    }
    Ok(value)
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum LyricsControl {
    Read {
        recording_id: uuid::Uuid,
        local_only: bool,
    },
    Offset {
        recording_id: uuid::Uuid,
        offset_ms: i32,
    },
}

#[tauri::command]
pub(super) async fn android_lyrics_control(
    state: State<'_, AndroidDownloads>,
    command: LyricsControl,
) -> Result<Value, String> {
    if matches!(&command,LyricsControl::Offset{offset_ms,..} if !(-10000..=10000).contains(offset_ms))
    {
        return Err("VALIDATION_FAILED".into());
    }
    let handle = state.0.clone();
    let value: Value = tauri::async_runtime::spawn_blocking(move || {
        handle.run_mobile_plugin("lyricsControl", json!(command))
    })
    .await
    .map_err(|_| "LYRICS_UNAVAILABLE".to_owned())?
    .map_err(|_| "LYRICS_UNAVAILABLE".to_owned())?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(error.to_owned());
    }
    Ok(value)
}

#[tauri::command]
pub(super) async fn android_background_read(
    state: State<'_, AndroidDownloads>,
    kind: crate::android_account_core::sync::ArtworkKind,
    id: uuid::Uuid,
    local_only: bool,
) -> Result<Value, String> {
    if id.is_nil() {
        return Err("VALIDATION_FAILED".into());
    }
    let handle = state.0.clone();
    let value: Value = tauri::async_runtime::spawn_blocking(move || {
        handle.run_mobile_plugin(
            "backgroundControl",
            json!({"kind":kind,"id":id,"local_only":local_only}),
        )
    })
    .await
    .map_err(|_| "ARTWORK_UNAVAILABLE".to_owned())?
    .map_err(|_| "ARTWORK_UNAVAILABLE".to_owned())?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(error.to_owned());
    }
    Ok(value)
}
