//! Bounded local extension execution. Do not leak the parent environment or
//! the extension's raw output to application logs.
use super::manifest::Extension;
use crate::MusicError;
use serde_json::Value;
use std::{
    io::{Read, Seek, SeekFrom},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const LIMIT: u64 = 2 * 1024 * 1024;

pub(super) fn run(
    ext: &Extension,
    args: &[String],
    timeout: Duration,
    current: impl Fn() -> bool,
) -> Result<Vec<Value>, MusicError> {
    if !current() {
        return Err(MusicError::ProviderFailed);
    }
    let failure = |_| MusicError::ProviderFailed;
    let mut out = tempfile::tempfile().map_err(failure)?;
    let err = tempfile::tempfile().map_err(failure)?;
    let mut command = Command::new(&ext.program);
    command
        .args(args)
        .current_dir(&ext.data)
        .env_clear()
        .env("FLACORA_EVENTS", "1")
        .env("FLACORA_VERSION", "1.0.9")
        .stdin(Stdio::null())
        .stdout(Stdio::from(out.try_clone().map_err(failure)?))
        .stderr(Stdio::from(err.try_clone().map_err(failure)?));
    for key in [
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "PATH",
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "LANG",
        "LC_ALL",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.envs(ext.env()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(failure)?;
    let start = Instant::now();
    loop {
        let output_ok = out.metadata().is_ok_and(|m| m.len() <= LIMIT)
            && err.metadata().is_ok_and(|m| m.len() <= LIMIT);
        if !output_ok || !current() || start.elapsed() >= timeout {
            #[cfg(unix)]
            {
                let _ = Command::new("kill")
                    .args(["-KILL", &format!("-{}", child.id())])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            #[cfg(windows)]
            {
                if let Some(system) = std::env::var_os("SystemRoot") {
                    let _ = Command::new(
                        std::path::PathBuf::from(system)
                            .join("System32")
                            .join("taskkill.exe"),
                    )
                    .args(["/PID", &child.id().to_string(), "/T", "/F"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(if start.elapsed() >= timeout {
                MusicError::ProviderTimeout
            } else {
                MusicError::ProviderFailed
            });
        }
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => return Err(MusicError::ProviderFailed),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(MusicError::ProviderFailed);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
        }
    }
    out.seek(SeekFrom::Start(0)).map_err(failure)?;
    let mut bytes = Vec::new();
    out.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    if bytes.len() as u64 > LIMIT {
        return Err(MusicError::ProviderFailed);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| MusicError::ProviderFailed)?;
    let events: Vec<Value> = text
        .lines()
        .filter_map(|line| line.strip_prefix("@flacora "))
        .filter_map(|json| serde_json::from_str(json).ok())
        .take(4096)
        .collect();
    if events.iter().any(|event| event["event"] == "error") {
        return Err(MusicError::ProviderFailed);
    }
    Ok(events)
}
