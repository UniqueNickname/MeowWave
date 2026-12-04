fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "native_runtime",
            "auth_connect",
            "auth_profile",
            "auth_logout",
        ]),
    ))
    .expect("failed to configure MeowWave Tauri runtime");
}
