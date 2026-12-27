#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(target_os = "windows")]
    {
        let defaults: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/desktop-settings.rs"));
        for &(name, value) in defaults {
            if std::env::var_os(name).is_none() {
                std::env::set_var(name, value);
            }
        }
    }
    meowwave_client::run();
}
