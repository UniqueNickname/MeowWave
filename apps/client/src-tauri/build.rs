fn main() {
    println!("cargo:rerun-if-changed=migrations");
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "native_runtime",
            "auth_connect",
            "auth_profile",
            "auth_logout",
            "auth_devices",
            "auth_revoke_device",
            "catalog_page",
            "playlist_page",
            "playlist_create",
            "playlist_items",
            "playlist_insert",
            "playlist_remove",
            "playlist_move",
            "sync_snapshot",
            "playlist_removal_conflicts",
            "resolve_playlist_removal",
            "playlist_creation_conflicts",
            "resolve_playlist_creation",
            "audio_open",
            "audio_control",
        ]),
    ))
    .expect("failed to configure MeowWave Tauri runtime");
}
