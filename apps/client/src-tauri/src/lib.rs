use serde::Serialize;

#[derive(Serialize)]
struct RuntimeInfo {
    platform: &'static str,
    architecture: &'static str,
    version: &'static str,
}

#[tauri::command]
fn native_runtime() -> RuntimeInfo {
    RuntimeInfo {
        platform: std::env::consts::OS,
        architecture: std::env::consts::ARCH,
        version: env!("CARGO_PKG_VERSION"),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![native_runtime])
        .run(tauri::generate_context!())
        .expect("failed to start MeowWave");
}
