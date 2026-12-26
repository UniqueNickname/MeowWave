//! Bounded local extension execution. Do not leak the parent environment or
//! the extension's raw output to application logs.
use super::manifest::Extension;
use crate::MusicError;
use serde_json::Value;

mod diag;
use diag::{PipeOutput, PipeSummary};
use std::{
    fs::File,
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
    let mut out =
        tempfile::tempfile().map_err(|error| diag::local_failure(ext, "stdout_setup", &error))?;
    let mut err =
        tempfile::tempfile().map_err(|error| diag::local_failure(ext, "stderr_setup", &error))?;
    let mut command = Command::new(&ext.program);
    command
        .args(args)
        .current_dir(&ext.data)
        .env_clear()
        .env("FLACORA_EVENTS", "1")
        .env("FLACORA_VERSION", "1.0.9")
        .stdin(Stdio::null())
        .stdout(Stdio::from(out.try_clone().map_err(|error| {
            diag::local_failure(ext, "stdout_clone", &error)
        })?))
        .stderr(Stdio::from(err.try_clone().map_err(|error| {
            diag::local_failure(ext, "stderr_clone", &error)
        })?));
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
    command.envs(ext.env().inspect_err(|_| {
        diag::process_failure(ext, "extension_environment", "invalid_manifest_environment");
    })?);
    // Match the upstream helper protocol, for explicitly installed FFmpeg-
    // dependent extensions. Never inherit an unrelated FLACORA_HOME.
    if let Some(home) = ext.ffmpeg_home() {
        command.env("FLACORA_HOME", home);
    }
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
    let mut child = command.spawn().map_err(|error| {
        trace(ext, "spawn_failed", None, &[], Duration::ZERO, None);
        diag::local_failure(ext, "spawn", &error)
    })?;
    let start = Instant::now();
    let status = loop {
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
            trace(
                ext,
                if !output_ok {
                    "output_limit"
                } else if start.elapsed() >= timeout {
                    "timeout"
                } else {
                    "cancelled"
                },
                None,
                &[],
                start.elapsed(),
                None,
            );
            return Err(if start.elapsed() >= timeout {
                MusicError::ProviderTimeout
            } else {
                MusicError::ProviderFailed
            });
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                trace(ext, "wait_failed", None, &[], start.elapsed(), None);
                return Err(diag::local_failure(ext, "wait", &error));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
        }
    };
    // Like Flacora itself, consume protocol events from both pipes, including
    // failed invocations. Never log their unrestricted text or raw JSON.
    let (mut output, stderr) = match (read_events(&mut out), read_events(&mut err)) {
        (Ok(stdout), Ok(stderr)) => (stdout, stderr),
        _ => {
            trace(
                ext,
                "invalid_output",
                status.code(),
                &[],
                start.elapsed(),
                None,
            );
            return Err(MusicError::ProviderFailed);
        }
    };
    output.events.extend(stderr.events);
    let events = output.events;
    let failed = !status.success() || events.iter().any(|event| event["event"] == "error");
    trace(
        ext,
        if failed {
            "extension_failed"
        } else {
            "completed"
        },
        status.code(),
        &events,
        start.elapsed(),
        Some((&output.summary, &stderr.summary)),
    );
    if failed {
        return Err(MusicError::ProviderFailed);
    }
    Ok(events)
}

fn read_events(file: &mut File) -> Result<PipeOutput, MusicError> {
    let failure = |_| MusicError::ProviderFailed;
    file.seek(SeekFrom::Start(0)).map_err(failure)?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    if bytes.len() as u64 > LIMIT {
        return Err(MusicError::ProviderFailed);
    }
    // Preserve the protocol parser's existing limits. Summaries contain only
    // fixed vocabulary and counts, never unstructured output or arbitrary JSON.
    Ok(PipeOutput::parse(&bytes))
}

fn error_code(event: &Value) -> &'static str {
    match event["code"].as_str().unwrap_or_default() {
        "network" => "network",
        "timeout" => "timeout",
        "service_unavailable" => "service_unavailable",
        "rate_limited" => "rate_limited",
        "unsupported" => "unsupported",
        "not_found" => "not_found",
        "no_usable_links" => "no_usable_links",
        "quality_unavailable" => "quality_unavailable",
        "auth_required" | "authentication_required" | "unauthorized" => "authentication_required",
        "forbidden" => "forbidden",
        _ if event["message"]
            .as_str()
            .is_some_and(|message| message.contains("returned non-zero exit status")) =>
        {
            "upstream_command_failed"
        }
        _ => "unknown",
    }
}

fn trace(
    ext: &Extension,
    result: &str,
    exit_code: Option<i32>,
    events: &[Value],
    elapsed: Duration,
    pipes: Option<(&PipeSummary, &PipeSummary)>,
) {
    crate::search_trace::event("flacora_extension_finished", || {
        serde_json::json!({
            "extension":ext.id(),
            "result":result,
            "exit_code":exit_code,
            "elapsed_ms":elapsed.as_millis().min(u64::MAX as u128) as u64,
            "events":events.len(),
            "saved_events":events.iter().filter(|e|e["event"]=="saved").count(),
            "errors":events.iter().filter(|e|e["event"]=="error").take(8).map(error_code).collect::<Vec<_>>(),
            "failure_without_error_event": result == "extension_failed" && !events.iter().any(|e| e["event"]=="error"),
            "stdout": pipes.map(|(stdout, _)| stdout),
            "stderr": pipes.map(|(_, stderr)| stderr),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn protocol_error_codes_are_allowlisted_and_raw_text_is_not_needed() {
        let mut pipe = tempfile::tempfile().unwrap();
        writeln!(pipe, r#"Error: private token"#).unwrap();
        writeln!(
            pipe,
            r#"@flacora {{"event":"error","code":"rate_limited","message":"private"}}"#
        )
        .unwrap();
        writeln!(
            pipe,
            r#"@flacora {{"event":"error","code":"private-token","message":"private"}}"#
        )
        .unwrap();
        writeln!(pipe, r#"@flacora {{"event":"error","code":"unknown","message":"Command [private] returned non-zero exit status 1."}}"#).unwrap();
        let events = read_events(&mut pipe).unwrap().events;
        assert_eq!(events.len(), 3);
        assert_eq!(
            events.iter().map(error_code).collect::<Vec<_>>(),
            ["rate_limited", "unknown", "upstream_command_failed"]
        );
    }
}
