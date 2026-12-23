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
