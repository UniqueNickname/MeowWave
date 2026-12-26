//! Approved YouTube audio; edits affect only the temporary local copy.
use std::{
    io::{Read, Seek, SeekFrom},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use super::*;
use crate::music::MusicProvider;
use meowwave_native_music::audio_provenance::{AudioOrigin, AudioProvenance, Delivery, Method};

pub(super) async fn run(
    auth: &AuthClient,
    job: &Arc<Job>,
    target: &FileRecording,
    discovery_id: Option<&str>,
    video: &str,
    mode: &str,
) -> Result<(), AudioError> {
    if !MusicProvider::Youtube.valid_id(video) {
        return Err(AudioError::ExternalSourceMissing);
    }
    {
        let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
        if profile.device != job.scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        if profile.verified_managed(target.id).await?.is_some() {
            job.advance(Phase::Committing)?;
            return Ok(());
        }
    }
    if !crate::music::provider_policy::effective(
        auth,
        &job.scope,
        meowwave_native_music::provider_registry::central::SourceOperation::Download,
    )
    .await
    .enabled(MusicProvider::Youtube)
    {
        return Err(AudioError::ExternalProviderUnavailable);
    }
    let expected = expected_duration(target.duration_ms, None);
    if mode != "keep" && expected.is_none() {
        return Err(AudioError::DownloadIdentityMismatch);
    }
    job.attempt(Phase::Waiting, Some(DownloadAttempt::Storage))?;
    let (source_title, actual_ms) = crate::downloads::local_file::review::selected_source(
        auth,
        &job.scope,
        target.id,
        discovery_id,
        video,
    )
    .await?;
    let origin = AudioOrigin::descriptor(
        MusicProvider::Youtube,
        video,
        if mode == "keep" {
            Method::ManualSelection
        } else {
            Method::ManualEdit
        },
        None,
    );
    let prepared = tokio::select! {
        result = crate::library::catalog::storage::external::exact_source_audio(
            auth, &job.scope, MusicProvider::Youtube, video, &source_title, actual_ms,
        ) => result.map_err(|error| if error == AudioError::PlaybackStoragePending { AudioError::DownloadStorageWaiting } else { error })?.audio,
        _ = async { while job.progress(0) { tokio::time::sleep(Duration::from_secs(1)).await; } } => return Err(AudioError::DownloadCanceled),
    };
    job.advance(Phase::Verifying)?;
    let worker = job.clone();
    let mode = mode.to_owned();
    let (audio, duration, _prepared) = tauri::async_runtime::spawn_blocking(move || {
        let actual = inspect_with_duration(&prepared.path, None)?;
        let audio = if mode == "keep" {
            prepared.path.clone()
        } else {
            let expected = expected.ok_or(AudioError::DownloadIdentityMismatch)?;
            if check_duration(actual, expected).is_ok() {
                prepared.path.clone()
            } else {
                if actual <= expected as i64 {
                    return Err(AudioError::DownloadIdentityMismatch);
                }
                trim(&prepared.path, actual, expected, &mode, &worker)?
            }
        };
        let duration = inspect_with_duration(&audio, if mode == "keep" { None } else { expected })?;
        if audio != prepared.path {
            std::fs::remove_file(&prepared.path)
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        }
        Ok::<_, AudioError>((audio, duration, prepared))
    })
    .await
    .map_err(|_| AudioError::AudioFormatUnsupported)??;
    let metadata = Metadata::prepare_for_file(auth, &job.scope, target, &audio).await;
    let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
    if profile.device != job.scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    job.check_commit_budget(&mut profile, &audio).await?;
    job.advance(Phase::Committing)?;
    // The local edit does not verify the remote source.
    let asset = profile
        .commit_managed(
            target.id,
            target.title.clone(),
            &audio,
            duration,
            &metadata,
            CommitOrigin::new(AudioProvenance::new(Delivery::Manual, origin)),
        )
        .await?;
    profile
        .offer_storage_baseline(target.id, &asset.sha256)
        .await?;
    Ok(())
}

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

fn execute(mut command: Command, job: &Job) -> Result<String, AudioError> {
    let mut log = tempfile::tempfile().map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    command.stderr(
        log.try_clone()
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
    );
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            AudioError::FfmpegUnavailable
        } else {
            AudioError::AudioFormatUnsupported
        }
    })?;
    let started = Instant::now();
    loop {
        let bytes = lock(&job.state)?.bytes;
        if !job.progress(bytes)
            || started.elapsed() > Duration::from_secs(120)
            || !log.metadata().is_ok_and(|meta| meta.len() <= 256 * 1024)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if running(lock(&job.state)?.phase) {
                AudioError::AudioFormatUnsupported
            } else {
                AudioError::DownloadCanceled
            });
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(AudioError::AudioFormatUnsupported),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AudioError::AudioFormatUnsupported);
            }
        }
    }
    log.seek(SeekFrom::Start(0))
        .map_err(|_| AudioError::AudioFormatUnsupported)?;
    let mut output = String::new();
    log.take(256 * 1024)
        .read_to_string(&mut output)
        .map_err(|_| AudioError::AudioFormatUnsupported)?;
    Ok(output)
}

fn trailing_silence(log: &str, actual_ms: i64, expected_ms: u64) -> Option<f64> {
    let mut start = None;
    let mut end = None;
    for line in log.lines() {
        if let Some(value) = line
            .split_once("silence_start: ")
            .and_then(|(_, value)| value.split_whitespace().next())
        {
            start = value.parse::<f64>().ok();
            end = None;
        }
        if let Some(value) = line
            .split_once("silence_end: ")
            .and_then(|(_, value)| value.split_whitespace().next())
        {
            end = value.parse::<f64>().ok();
        }
    }
    let (start, end) = (start?, end?);
    let actual = actual_ms as f64 / 1000.0;
    let expected = expected_ms as f64 / 1000.0;
    (start.is_finite()
        && end.is_finite()
        && start > 0.0
        && end > start
        && (end - actual).abs() <= 0.25
        && (start - expected).abs() <= 5.0)
        .then_some(start)
}

fn trim(
    input: &Path,
    actual: i64,
    expected: u64,
    mode: &str,
    job: &Job,
) -> Result<PathBuf, AudioError> {
    let cutoff = match mode {
        "silence" => {
            let mut probe = ffmpeg(input);
            probe.args([
                "-map",
                "0:a:0",
                "-af",
                "silencedetect=noise=-55dB:d=0.5",
                "-f",
                "null",
                "-",
            ]);
            let log = execute(probe, job)?;
            trailing_silence(&log, actual, expected)
                .ok_or(AudioError::DownloadTrailingSilenceNotFound)?
        }
        "cut" => expected as f64 / 1000.0,
        _ => return Err(AudioError::DownloadIdentityMismatch),
    };
    let extension = input
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or(AudioError::AudioFormatUnsupported)?;
    let output = input.with_file_name(format!("reviewed.{extension}"));
    let mut command = ffmpeg(input);
    command.args(["-n", "-map", "0:a:0", "-vn", "-c:a", "copy", "-t"]);
    command.arg(format!("{cutoff:.3}")).arg(&output);
    execute(command, job)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_trailing_silent_segment_near_catalog_duration_is_trimmed() {
        let log = "silence_start: 10\nsilence_end: 12\nsilence_start: 213\nsilence_end: 226";
        assert_eq!(trailing_silence(log, 226_000, 213_000), Some(213.0));
        assert_eq!(trailing_silence(log, 230_000, 213_000), None);
        assert_eq!(trailing_silence(log, 226_000, 200_000), None);
        assert_eq!(
            trailing_silence("silence_start: 213", 226_000, 213_000),
            None
        );
    }
}
