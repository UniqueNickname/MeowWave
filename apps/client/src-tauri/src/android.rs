//! Android runtime. Account handling is native; desktop and external audio adapters stay out.
use super::{android_account, android_storage::verify_app_storage};
use tauri::Manager;

pub(super) fn run() {
    tauri::Builder::default()
        .plugin(android_account::plugin())
        .setup(|app| {
            verify_app_storage(&app.path().app_data_dir()?)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            super::native_runtime,
            android_account::android_auth_status,
            android_account::android_auth_login,
            android_account::android_auth_scan,
            android_account::android_auth_claim,
            android_account::android_auth_poll,
            android_account::android_auth_cancel,
            android_account::android_auth_logout,
            android_account::android_auth_change_password,
            android_account::android_sync_step,
            android_account::android_sync_set_like,
            android_account::android_sync_like_state,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start MeowWave Android");
}
