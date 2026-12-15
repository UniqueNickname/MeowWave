//! Best-effort silence trimming for temporary, unverified auditions.
use std::{
    io::{Read, Seek, SeekFrom},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::music::PreparedAudio;

const MAX_LOG: u64 = 256 * 1024;

fn ffmpeg(input: &Path) -> Command {
    let mut command =
        Command::new(std::env::var_os("MEOWWAVE_FFMPEG_PATH").unwrap_or_else(|| "ffmpeg".into()));
    command.creation_flags(0x08000000);
    command.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "info",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ]);
    command.arg(input);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command
}

fn execute(mut command: Command, active: &impl Fn() -> bool) -> Option<String> {
    if !active() {
        return None;
    }
    let mut log = tempfile::tempfile().ok()?;
    command.stderr(log.try_clone().ok()?);
    let mut child = command.spawn().ok()?;
    let started = Instant::now();
    loop {
        if !active()
            || started.elapsed() > Duration::from_secs(30)
            || !log.metadata().is_ok_and(|meta| meta.len() <= MAX_LOG)
        {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    log.seek(SeekFrom::Start(0)).ok()?;
    let mut output = String::new();
    log.take(MAX_LOG).read_to_string(&mut output).ok()?;
    Some(output)
}

fn edge_bounds(log: &str, actual_ms: u64, expected_ms: u64) -> Option<(f64, Option<f64>)> {
    let actual = actual_ms as f64 / 1000.0;
    let expected = expected_ms as f64 / 1000.0;
    let mut first = 0.0_f64;
    let mut last = actual;
    let mut start = None;
    for line in log.lines() {
        if let Some(value) = line
            .split_once("silence_start: ")
            .and_then(|(_, value)| value.split_whitespace().next())
        {
            start = value.parse::<f64>().ok();
        }
        if let Some(value) = line
            .split_once("silence_end: ")
            .and_then(|(_, value)| value.split_whitespace().next())
        {
            let end = value.parse::<f64>().ok();
            if let (Some(start), Some(end)) = (start.take(), end) {
                if !start.is_finite() || !end.is_finite() || end <= start {
                    continue;
                }
                if start.abs() <= 0.05 {
                    first = end;
                }
                if (end - actual).abs() <= 0.25 {
                    last = start;
                }
            }
        }
    }
    // Never cut musical content or shorten a song to an arbitrary duration.
    let remaining = last - first;
    (remaining > 0.0
        && (remaining - expected).abs() < (actual - expected).abs()
        && remaining >= expected - 5.0
        && (first > 0.0 || last < actual))
        .then_some((first, (last < actual).then_some(remaining)))
}

pub(super) fn trim_edges(
    audio: &mut PreparedAudio,
    actual: u64,
    expected: u64,
    active: impl Fn() -> bool,
) {
    if actual <= expected.saturating_add(5_000) {
        return;
    }
    let mut probe = ffmpeg(&audio.path);
    probe.args([
        "-map",
        "0:a:0",
        "-af",
        "silencedetect=noise=-55dB:d=0.5",
        "-f",
        "null",
        "-",
    ]);
    let Some((start, length)) =
        execute(probe, &active).and_then(|log| edge_bounds(&log, actual, expected))
    else {
        return;
    };
    let Some(extension) = audio.path.extension().and_then(|ext| ext.to_str()) else {
        return;
    };
    let output = audio.path.with_file_name(format!("preview.{extension}"));
    let mut command = ffmpeg(&audio.path);
    command.args(["-n", "-map", "0:a:0", "-vn", "-c:a", "copy", "-ss"]);
    command.arg(format!("{start:.3}"));
    if let Some(length) = length {
        command.arg("-t").arg(format!("{length:.3}"));
    }
    command.arg(&output);
    if execute(command, &active).is_some() && output.metadata().is_ok_and(|meta| meta.len() > 0) {
        audio.path = output;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_only_edge_silence_and_preserves_internal_pauses() {
        let log = "silence_start: 0\nsilence_end: 3\nsilence_start: 10\nsilence_end: 13\nsilence_start: 183\nsilence_end: 190";
        assert_eq!(edge_bounds(log, 190_000, 180_000), Some((3.0, Some(180.0))));
        assert_eq!(edge_bounds(log, 190_000, 188_000), None);
        assert_eq!(
            edge_bounds("silence_start: 10\nsilence_end: 20", 190_000, 180_000),
            None
        );
    }
}
