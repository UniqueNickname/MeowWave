//! Android runtime. Account handling is native; desktop and external audio adapters stay out.
use super::{
    android_account, android_downloads, android_playback, android_storage::verify_app_storage,
};
use tauri::Manager;

pub(super) fn run() {
    tauri::Builder::default()
        .plugin(android_account::plugin())
        .plugin(android_playback::plugin())
        .plugin(android_downloads::plugin())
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
            android_account::android_auth_change_server,
            android_account::android_auth_devices,
            android_account::android_auth_revoke_device,
            android_account::android_sync_status,
            android_account::android_sync_wake,
            android_account::android_sync_set_like,
            android_account::android_sync_like_state,
            android_account::android_sync_collection_state,
            android_account::android_sync_set_collection,
            android_account::android_sync_playlist_mutate,
            android_account::android_sync_playlist_read,
            android_account::android_sync_playlist_list,
            android_account::android_sync_conflicts,
            android_account::android_sync_discard_conflict,
            android_account::android_sync_retry_conflict,
            android_account::android_sync_recording,
            android_account::android_sync_catalog_page,
            android_account::android_browse,
            android_account::android_personal,
            android_account::android_sync_collection_page,
            android_playback::android_playback_snapshot,
            android_playback::android_playback_queue,
            android_playback::android_playback_control,
            android_downloads::android_download_control,
            android_downloads::android_lyrics_control,
            android_downloads::android_background_read,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start MeowWave Android");
}
