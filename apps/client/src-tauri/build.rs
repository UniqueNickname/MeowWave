fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&["native_runtime"])),
    )
    .expect("failed to configure MeowWave Tauri runtime");
}
