use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::PathBuf,
};

use tauri::{AppHandle, Manager};

use super::*;
use crate::library::catalog::file_import::{self, FileRecording};

mod review_audio;
mod vk_audio;
use crate::library::local_audio::managed::CommitOrigin;

pub(super) fn begin_job(
    service: &DownloadService,
    scope: ProfileScope,
    recording: Uuid,
    byte_budget: u64,
    automatic: bool,
    upgrade: Option<crate::library::local_audio::managed::QualityUpgrade>,
) -> Result<super::JobRun, AudioError> {
    let job = Arc::new(Job {
        scope,
        byte_budget,
        automatic,
        upgrade,
        state: Mutex::new(DownloadStatus {
            recording_id: recording,
            phase: Phase::Resolving,
            bytes: 0,
            deferred: false,
            error: None,
            attempt: None,
        }),
    });
    {
        let mut active = lock(&service.active)?;
        if let Some(previous) = &*active {
            // A canceled worker still owns its lease until it has reaped yt-dlp.
            if Arc::strong_count(previous) > 1 || running(lock(&previous.state)?.phase) {
                return Err(AudioError::DownloadBusy);
            }
        }
        *active = Some(job.clone());
    }
    Ok(super::JobRun(job))
}

pub(in crate::downloads) async fn enqueue(
    app: &AppHandle,
    auth: &AuthClient,
    request: crate::downloads::local_file::FileImportRequest,
) -> Result<Option<String>, AudioError> {
    let original_scope = scope(auth).await?;
    let Some(path) = pick(app).await? else {
        return Ok(None);
    };
    let operation = crate::library::local_audio::local_file_queue::enqueue(
        auth,
        &original_scope,
        request,
        &path,
    )
    .await?;
    Ok(Some(operation))
}

pub(in crate::downloads) async fn enqueue_vk(
    auth: &AuthClient,
    request: crate::downloads::local_file::FileImportRequest,
    id: &str,
) -> Result<String, AudioError> {
    if !crate::downloads::local_file::valid_vk_audio_id(id) {
        return Err(AudioError::ExternalSourceMissing);
    }
    let scope = scope(auth).await?;
    vk_audio::api_key()?;
    crate::library::local_audio::local_file_queue::enqueue_vk(auth, &scope, request, id).await
}

pub(super) async fn process_next(
    service: &DownloadService,
    auth: &AuthClient,
) -> Result<bool, AudioError> {
    use crate::library::local_audio::local_file_queue;
    let Ok(_lease) = service.maintenance.try_lock() else {
        return Ok(true);
    };
    let scope = scope(auth).await?;
    let Some(selection) = local_file_queue::claim(auth, &scope).await? else {
        return Ok(false);
    };
    let mut recording = None;
    let result = async {
        let target = file_import::resolve(
            auth,
            &scope,
            selection
                .recording_id
                .as_deref()
                .and_then(|id| Uuid::parse_str(id).ok()),
            selection.discovery_id.as_deref(),
        )
        .await
        .map_err(|error| {
            if selection.source_kind == "vk" && error == AudioError::ExternalProviderUnavailable {
                AudioError::DownloadCatalogUnavailable
            } else {
                error
            }
        })?;
        recording = Some(target.id);
        local_file_queue::resolved(auth, &scope, &selection.operation_id, target.id).await?;
        let (directory, budget) = {
            let profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
            if profile.device != scope.device {
                return Err(AudioError::AudioProfileUnavailable);
            }
            let directory = profile.managed_directory()?;
            fs::create_dir_all(&directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
            let budget =
                crate::library::local_audio::auto_download::free_bytes(&directory).unwrap_or(0) / 2;
            (directory, budget)
        };
        let job = begin_job(service, scope.clone(), target.id, budget, false, None)?;
        let result = if selection.source_kind == "vk" {
            vk_audio::run(auth, &job, &target, &directory, &selection.source_path).await
        } else if let Some(mode) = selection.review_mode.as_deref() {
            review_audio::run(
                auth,
                &job,
                &target,
                selection.discovery_id.as_deref(),
                &selection.source_path,
                mode,
            )
            .await
        } else {
            run_file(
                auth,
                &job,
                &target,
                &directory,
                PathBuf::from(&selection.source_path),
            )
            .await
        };
        job.finish(&result);
        result
    }
    .await;
    local_file_queue::finish(auth, &scope, &selection, recording, &result).await?;
    result.map(|()| true)
}

async fn pick(app: &AppHandle) -> Result<Option<PathBuf>, AudioError> {
    let window = app
        .get_webview_window("main")
        .ok_or(AudioError::AudioUnavailable)?;
    let (reply, result) = tokio::sync::oneshot::channel();
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let chosen = owner
                .hwnd()
                .map_err(|_| AudioError::AudioUnavailable)
                .and_then(|handle| {
                    crate::library::collection_files::pick_file(
                        handle,
                        "Audio files\0*.m4a;*.mp3;*.flac;*.wav\0\0",
                    )
                    .map_err(|_| AudioError::AudioUnavailable)
                });
            let _ = reply.send(chosen);
        })
        .map_err(|_| AudioError::AudioUnavailable)?;
    result.await.map_err(|_| AudioError::AudioUnavailable)?
}

async fn run_file(
    auth: &AuthClient,
    job: &Arc<Job>,
    target: &FileRecording,
    directory: &Path,
    path: PathBuf,
) -> Result<(), AudioError> {
    let mut acquisition = CommitOrigin::default();
    {
        let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
        if profile.device != job.scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        if let Some((asset, _)) = profile.verified_managed(target.id).await? {
            if extension(&path)?.as_str() == "flac" && !asset.extension.eq_ignore_ascii_case("flac")
            {
                acquisition.upgrade = Some(
                    crate::library::local_audio::managed::QualityUpgrade::imported_flac(
                        target.id,
                        asset.asset_id,
                    ),
                );
            } else {
                if !job.progress(asset.size_bytes as u64) {
                    return Err(AudioError::DownloadCanceled);
                }
                job.advance(Phase::Committing)?;
                return Ok(());
            }
        }
    }
    let expected =
        expected_duration(target.duration_ms, None).ok_or(AudioError::DownloadIdentityMismatch)?;
    job.attempt(Phase::Downloading, Some(DownloadAttempt::LocalImport))?;
    let worker = job.clone();
    let directory = directory.to_owned();
    let (staging, audio) =
        tauri::async_runtime::spawn_blocking(move || stage(&path, &directory, &worker))
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)??;
    if acquisition.upgrade.is_none() && extension(&audio)? == "flac" && !auth.wake.offline() {
        acquisition.replace_shared =
            crate::library::catalog::storage::has_non_flac(auth, &job.scope, target.id).await;
    }
    verify_and_commit(auth, job, target, &audio, expected, acquisition).await?;
    drop(staging);
    Ok(())
}

async fn verify_and_commit(
    auth: &AuthClient,
    job: &Arc<Job>,
    target: &FileRecording,
    audio: &Path,
    expected: u64,
    acquisition: CommitOrigin,
) -> Result<(), AudioError> {
    job.advance(Phase::Verifying)?;
    let inspect_path = audio.to_owned();
    let duration = tauri::async_runtime::spawn_blocking(move || inspect(&inspect_path, expected))
        .await
        .map_err(|_| AudioError::AudioFormatUnsupported)??;
    let metadata = Metadata::prepare_for_file(auth, &job.scope, target, audio).await;
    let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
    if profile.device != job.scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    job.check_commit_budget(&mut profile, audio).await?;
    job.advance(Phase::Committing)?;
    profile
        .commit_managed(
            target.id,
            target.title.clone(),
            audio,
            duration,
            &metadata,
            acquisition,
        )
        .await?;
    Ok(())
}

fn extension(path: &Path) -> Result<String, AudioError> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(extension.as_str(), "m4a" | "mp3" | "flac" | "wav") {
        Ok(extension)
    } else {
        Err(AudioError::AudioFormatUnsupported)
    }
}

fn signature(extension: &str, header: &[u8]) -> bool {
    match extension {
        "m4a" => header.get(4..8).is_some_and(|bytes| bytes == b"ftyp"),
        "mp3" => {
            header.starts_with(b"ID3")
                || header
                    .get(..2)
                    .is_some_and(|bytes| bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0)
        }
        "flac" => header.starts_with(b"fLaC"),
        "wav" => {
            (header.starts_with(b"RIFF") || header.starts_with(b"RF64"))
                && header.get(8..12).is_some_and(|bytes| bytes == b"WAVE")
        }
        _ => false,
    }
}

fn stage(
    source: &Path,
    directory: &Path,
    job: &Job,
) -> Result<(tempfile::TempDir, PathBuf), AudioError> {
    let extension = extension(source)?;
    let info = fs::symlink_metadata(source).map_err(|_| AudioError::FileMissing)?;
    if !info.is_file() || info.file_attributes() & 0x400 != 0 || info.len() == 0 {
        return Err(AudioError::AudioFormatUnsupported);
    }
    if info.len() > job.byte_budget {
        return Err(AudioError::AudioLinkStorageUnavailable);
    }
    let mut input = File::open(source).map_err(|_| AudioError::FileMissing)?;
    let mut header = [0_u8; 12];
    input
        .read_exact(&mut header)
        .map_err(|_| AudioError::AudioFormatUnsupported)?;
    if !signature(&extension, &header) {
        return Err(AudioError::AudioFormatUnsupported);
    }
    let staging =
        tempfile::tempdir_in(directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let audio = staging.path().join(format!("audio.{extension}"));
    let mut output = File::create(&audio).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    output
        .write_all(&header)
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let mut total = header.len() as u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        if total > info.len() || !job.transfer_progress(total) {
            return Err(AudioError::DownloadCanceled);
        }
        let read = input
            .read(&mut buffer)
            .map_err(|_| AudioError::FileMissing)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > info.len() || total > job.byte_budget {
            return Err(AudioError::AudioFormatUnsupported);
        }
        output
            .write_all(&buffer[..read])
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    }
    if total != info.len() {
        return Err(AudioError::AudioFormatUnsupported);
    }
    output
        .sync_all()
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    Ok((staging, audio))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricts_extensions_and_rejects_mislabeled_files() {
        assert_eq!(extension(Path::new("track.MP3")).unwrap(), "mp3");
        assert!(extension(Path::new("track.exe")).is_err());
        assert!(signature("mp3", b"ID3abcdefghijk"));
        assert!(signature("flac", b"fLaCabcdefgh"));
        assert!(signature("wav", b"RIFF1234WAVE"));
        assert!(signature("m4a", b"1234ftypM4A "));
        assert!(!signature("wav", b"RIFF1234AVI "));
        assert!(!signature("mp3", b"fLaCabcdefgh"));
        assert!(!signature("m4a", b"not audio"));
    }
}
