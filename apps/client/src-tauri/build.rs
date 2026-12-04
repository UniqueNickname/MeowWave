fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "native_runtime",
            "auth_connect",
            "auth_profile",
            "auth_logout",
            "auth_devices",
            "auth_revoke_device",
            "catalog_page",
            "audio_open",
            "audio_control",
        ]),
    ))
    .expect("failed to configure MeowWave Tauri runtime");
}
