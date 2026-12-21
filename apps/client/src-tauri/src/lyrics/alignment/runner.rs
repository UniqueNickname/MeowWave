//! CPU-only child processes. Inputs travel through private local descriptors.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

use super::{
    input,
    queue::{Aligned, Failure},
    runner_limits::{local_path, Limits},
};

const MODEL: &str = include_str!("engine.py");
const MAX_OUTPUT: u64 = 512 * 1024;
pub(super) const MAX_AUDIO_MS: u64 = 480_000;
const MAX_WAV_BYTES: u64 = (MAX_AUDIO_MS / 1000 + 1) * 32_000 + 512;

pub(super) struct Engine {
    python: PathBuf,
    model: Option<PathBuf>,
}

pub(super) fn engine() -> Option<Engine> {
    let python = PathBuf::from(std::env::var_os("MEOWWAVE_LYRICS_ALIGNMENT_PYTHON")?);
    if !local_path(&python)
        || !python
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case("exe"))
        || !python.is_file()
    {
        return None;
    }
    let model = std::env::var_os("MEOWWAVE_LYRICS_ALIGNMENT_MODEL").map(PathBuf::from);
    if model
        .as_ref()
        .is_some_and(|model| !local_path(model) || !model.is_dir())
    {
        return None;
    }
    Some(Engine { python, model })
}

fn success(
    mut command: Command,
    limit: Duration,
    active: &impl Fn() -> bool,
    size: impl Fn() -> bool,
) -> Result<(), Failure> {
    if !active() {
        return Err(Failure::Cancelled);
    }
    let limits = Limits::new().map_err(|_| Failure::ResourceLimit)?;
    let mut child = command
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .spawn()
        .map_err(|_| Failure::ModelUnavailable)?;
    if !limits.track(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::ResourceLimit);
    }
    let started = Instant::now();
    loop {
        let failure = if !active() {
            Some(Failure::Cancelled)
        } else if started.elapsed() >= limit {
            Some(Failure::Timeout)
        } else if !size() {
            Some(Failure::ResourceLimit)
        } else {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(_)) | Err(_) => Some(Failure::AlignmentFailed),
                Ok(None) => None,
            }
        };
        if let Some(error) = failure {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[derive(Deserialize)]
struct Response {
    ok: bool,
    code: Option<Failure>,
    #[serde(flatten)]
    output: Option<Aligned>,
}

fn scrub_environment(command: &mut Command) {
    command.env_clear();
    // Keep only the system/DLL lookup and temporary-file environment. Never
    // inherit account keys, proxy authorization or hub credentials.
    for key in ["SystemRoot", "WINDIR", "PATH", "PATHEXT", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
}

fn invoke(
    python: &Path,
    payload: &serde_json::Value,
    active: &impl Fn() -> bool,
) -> Result<Response, Failure> {
    let mut stdin = tempfile::tempfile().map_err(|_| Failure::AlignmentFailed)?;
    serde_json::to_writer(&mut stdin, payload).map_err(|_| Failure::InvalidInput)?;
    stdin.flush().map_err(|_| Failure::AlignmentFailed)?;
    stdin
        .seek(SeekFrom::Start(0))
        .map_err(|_| Failure::AlignmentFailed)?;
    let mut output = tempfile::tempfile().map_err(|_| Failure::AlignmentFailed)?;
    let mut command = Command::new(python);
    scrub_environment(&mut command);
    command
        .args(["-I", "-B", "-c", MODEL])
        .stdin(stdin)
        .stdout(output.try_clone().map_err(|_| Failure::AlignmentFailed)?)
        .stderr(Stdio::null())
        .env("OMP_NUM_THREADS", "1")
        .env("OPENBLAS_NUM_THREADS", "1")
        .env("MKL_NUM_THREADS", "1");
    success(command, Duration::from_secs(300), active, || {
        output.metadata().is_ok_and(|file| file.len() <= MAX_OUTPUT)
    })?;
    output
        .seek(SeekFrom::Start(0))
        .map_err(|_| Failure::AlignmentFailed)?;
    serde_json::from_reader(output.take(MAX_OUTPUT + 1)).map_err(|_| Failure::AlignmentFailed)
}

fn container(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp3" => Some("mp3"),
        "flac" => Some("flac"),
        "m4a" | "mp4" | "mov" => Some("mov"),
        "ogg" | "opus" => Some("ogg"),
        "wav" => Some("wav"),
        "aac" => Some("aac"),
        "webm" | "mka" => Some("matroska"),
        _ => None,
    }
}

fn pcm(audio: &Path, wav: &Path, active: &impl Fn() -> bool) -> Result<(), Failure> {
    let program = if let Some(explicit) = std::env::var_os("MEOWWAVE_FFMPEG_PATH") {
        let path = PathBuf::from(explicit);
        (local_path(&path) && path.is_file()).then_some(path)
    } else {
        std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path)
                .map(|directory| directory.join("ffmpeg.exe"))
                .find(|path| local_path(path) && path.is_file())
        })
    }
    .ok_or(Failure::DecoderUnavailable)?;
    let mut ffmpeg = Command::new(program);
    scrub_environment(&mut ffmpeg);
    ffmpeg.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-protocol_whitelist",
        "file,pipe",
        "-threads",
        "1",
        "-filter_threads",
        "1",
        "-f",
        container(audio).ok_or(Failure::UnsupportedAudio)?,
    ]);
    // Explicit muxer and direct file input only; no playlist or remote protocols.
    if container(audio) == Some("mov") {
        ffmpeg.args(["-enable_drefs", "0"]);
    }
    ffmpeg
        .arg("-i")
        .arg(audio)
        .args([
            "-map",
            "0:a:0",
            "-map_metadata",
            "-1",
            "-vn",
            "-sn",
            "-dn",
            "-ar",
            "16000",
            "-ac",
            "1",
            "-t",
            "481",
            "-c:a",
            "pcm_s16le",
            "-threads",
            "1",
            "-f",
            "wav",
        ])
        .arg(wav)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    success(ffmpeg, Duration::from_secs(75), active, || {
        std::fs::metadata(wav).map_or(true, |m| m.len() <= MAX_WAV_BYTES)
    })
    .map_err(|failure| match failure {
        Failure::ModelUnavailable => Failure::DecoderUnavailable,
        Failure::AlignmentFailed => Failure::UnsupportedAudio,
        other => other,
    })
}

fn verified_copy(
    path: &Path,
    copy: &Path,
    expected: &str,
    active: &impl Fn() -> bool,
) -> Result<(), Failure> {
    let mut source = File::open(path).map_err(|_| Failure::AudioUnavailable)?;
    let mut target = File::create(copy).map_err(|_| Failure::AlignmentFailed)?;
    let mut buf = vec![0; 256 * 1024];
    let mut digest = Sha256::new();
    let mut size = 0_u64;
    loop {
        if !active() {
            return Err(Failure::Cancelled);
        }
        let count = source
            .read(&mut buf)
            .map_err(|_| Failure::AudioUnavailable)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        if size > input::MAX_AUDIO_BYTES {
            return Err(Failure::ResourceLimit);
        }
        digest.update(&buf[..count]);
        target
            .write_all(&buf[..count])
            .map_err(|_| Failure::AlignmentFailed)?;
    }
    if input::hex(&digest.finalize()) != expected {
        return Err(Failure::AudioChanged);
    }
    Ok(())
}

pub(super) fn align(
    engine: &Engine,
    audio: &Path,
    expected_audio: &str,
    lines: Vec<String>,
    active: impl Fn() -> bool,
) -> Result<Aligned, Failure> {
    if lines.len() > 180 || lines.iter().map(String::len).sum::<usize>() > 8192 {
        return Err(Failure::UnsupportedText);
    }
    if !local_path(&std::env::temp_dir()) {
        return Err(Failure::ResourceLimit);
    }
    let tmp = tempfile::Builder::new()
        .prefix("meowwave-alignment-")
        .tempdir()
        .map_err(|_| Failure::AlignmentFailed)?;
    if !local_path(audio) {
        return Err(Failure::UnsupportedAudio);
    }
    container(audio).ok_or(Failure::UnsupportedAudio)?;
    let copy = tmp
        .path()
        .join("managed")
        .with_extension(audio.extension().ok_or(Failure::UnsupportedAudio)?);
    verified_copy(audio, &copy, expected_audio, &active)?;
    let wav = tmp.path().join("alignment.wav");
    pcm(&copy, &wav, &active)?;
    let mut payload = serde_json::json!({ "audio_path": wav, "lines": lines });
    if let Some(model) = &engine.model {
        payload["model_path"] = serde_json::json!(model);
    }
    let response = invoke(&engine.python, &payload, &active)?;
    if response.ok {
        response.output.ok_or(Failure::AlignmentFailed)
    } else {
        Err(response.code.unwrap_or(Failure::AlignmentFailed))
    }
}
