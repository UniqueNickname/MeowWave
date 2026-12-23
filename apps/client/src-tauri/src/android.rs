//! Android runtime foundation. Credentials, player and Storage transfers are
//! intentionally absent until their native implementations are available.
use super::android_storage::verify_app_storage;
use tauri::Manager;

pub(super) fn run() {
    tauri::Builder::default()
        .setup(|app| {
            verify_app_storage(&app.path().app_data_dir()?)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![super::native_runtime])
        .run(tauri::generate_context!())
        .expect("failed to start MeowWave Android");
}
