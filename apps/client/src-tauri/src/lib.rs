use serde::Serialize;
use tauri::Manager;

mod auth;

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
        .setup(|app| {
            app.manage(auth::AuthClient::new()?);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            native_runtime,
            auth::auth_connect,
            auth::auth_profile,
            auth::auth_logout,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start MeowWave");
}
