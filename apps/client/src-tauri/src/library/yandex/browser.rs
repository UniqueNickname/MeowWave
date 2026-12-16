//! Open only the fixed provider verification page, never a renderer-supplied URL.
use super::AuthError;

pub(super) const SUPPORTED: bool = cfg!(any(windows, target_os = "linux", target_os = "macos"));

pub(super) fn open() -> Result<(), AuthError> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        std::process::Command::new("rundll32.exe")
            .args([
                "url.dll,FileProtocolHandler",
                "https://oauth.yandex.ru/device",
            ])
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|_| AuthError::ServiceUnavailable)?;
        Ok(())
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(program)
            .arg("https://oauth.yandex.ru/device")
            .spawn()
            .map_err(|_| AuthError::ServiceUnavailable)?;
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Err(AuthError::ServiceUnavailable)
    }
}
