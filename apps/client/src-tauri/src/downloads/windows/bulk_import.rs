//! One confirmed local file at a time, in the existing downloads lane.
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use crate::library::{
    catalog::file_import,
    local_audio::{
        layout,
        managed::{CommitOrigin, LocalImportOrigin},
    },
    local_audio_scan::queue,
    profile_db,
};

use super::*;

mod staging;
use staging::Staging;

fn storage_error(_: impl std::fmt::Debug) -> AudioError {
    AudioError::AudioLinkStorageUnavailable
}

fn native_path(value: &[u8]) -> Result<PathBuf, AudioError> {
    let (words, rest) = value.as_chunks::<2>();
    if words.is_empty() || !rest.is_empty() {
        return Err(AudioError::DownloadIdentityMismatch);
    }
    let wide = words
        .iter()
        .map(|word| u16::from_le_bytes(*word))
        .collect::<Vec<_>>();
    if wide.contains(&0) {
        return Err(AudioError::DownloadIdentityMismatch);
    }
    let path = PathBuf::from(OsString::from_wide(&wide));
    path.is_absolute()
        .then_some(path)
        .ok_or(AudioError::DownloadIdentityMismatch)
}

pub(super) async fn process(
    service: &DownloadService,
    auth: &AuthClient,
) -> Result<bool, AudioError> {
    let Ok(_lease) = service.maintenance.try_lock() else {
        return Ok(true);
    };
    let scope = scope(auth).await?;
    let mut db = profile_db::open_database(&scope.path)
        .await
        .map_err(storage_error)?;
    if !queue::needs_processing(&mut db, scope.device)
        .await
        .map_err(storage_error)?
    {
        return Ok(false);
    }
    {
        let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
        if profile.device != scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        profile.recover_import_placements().await?;
    }
    let tokens = queue::staged_tokens(&mut db, scope.device)
        .await
        .map_err(storage_error)?;
    if !tokens.is_empty() {
        let profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
        if profile.device != scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        let directory = profile.managed_directory()?;
        layout::ensure_directory(&directory)?;
        for id in tokens {
            let token = Uuid::parse_str(&id).map_err(storage_error)?;
            staging::cleanup(&directory, token).map_err(storage_error)?;
            queue::forget_stage(&mut db, scope.device, token)
                .await
                .map_err(storage_error)?;
        }
    }
    // The lane and maintenance lease ensure no second processing future is
    // active. Reset abandoned claims from a prior process/profile run.
    queue::recover(&mut db, scope.device)
        .await
        .map_err(storage_error)?;
    let Some(work) = queue::claim(&mut db, scope.device)
        .await
        .map_err(storage_error)?
    else {
        return Ok(false);
    };
    let result = run(service, auth, &scope, &work, &mut db).await;
    let result = match result.as_ref() {
        Ok(asset) => Ok(asset.as_deref()),
        Err(
            AudioError::DownloadBusy
            | AudioError::AudioProfileUnavailable
            | AudioError::DownloadCanceled,
        ) => Ok(None),
        Err(AudioError::FileMissing | AudioError::DownloadIdentityMismatch) => Err("file_changed"),
        Err(AudioError::AudioFormatUnsupported) => Err("invalid_audio"),
        Err(AudioError::ExternalProviderUnavailable | AudioError::ExternalSourceMissing) => {
            Err("catalog_unavailable")
        }
        Err(_) => Err("storage_unavailable"),
    };
    queue::finish(&mut db, &work, result)
        .await
        .map_err(storage_error)?;
    crate::library::local_audio_scan::diagnostics::copy_report(
        &scope,
        &mut db,
        &work.job_id,
        false,
    )
    .await;
    Ok(true)
}

async fn run(
    service: &DownloadService,
    auth: &AuthClient,
    scope: &ProfileScope,
    work: &queue::Work,
    db: &mut sqlx::SqliteConnection,
) -> Result<Option<String>, AudioError> {
    let recording = Uuid::parse_str(&work.recording_id).map_err(storage_error)?;
    let wanted_size = u64::try_from(work.size_bytes).map_err(storage_error)?;
    let source = native_path(&work.source_path)?;
    let mut upgrade = None;
    let (directory, budget) = {
        let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
        if profile.device != scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        if let Some((existing, _)) = profile.verified_managed(recording).await? {
            if existing.sha256 == work.sha256 && existing.size_bytes == work.size_bytes {
                if work.offer_to_storage {
                    profile.offer_existing_import(&existing).await?;
                }
                return Ok(Some(existing.asset_id));
            }
            if existing.extension.eq_ignore_ascii_case("flac")
                || !source
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
            {
                return Err(AudioError::DownloadIdentityMismatch);
            }
            upgrade = Some(
                crate::library::local_audio::managed::QualityUpgrade::imported_flac(
                    recording,
                    existing.asset_id,
                ),
            );
        }
        let directory = profile.managed_directory()?;
        layout::ensure_directory(&directory)?;
        let allocated =
            crate::library::local_audio::auto_download::free_bytes(&directory).unwrap_or(0) / 2;
        (directory, allocated)
    };
    let target = file_import::resolve(auth, scope, Some(recording), None).await?;
    if target.id != recording {
        return Err(AudioError::DownloadIdentityMismatch);
    }
    let expected = target
        .duration_ms
        .filter(|n| *n > 0)
        .ok_or(AudioError::DownloadIdentityMismatch)?;
    let job = local_file::begin_job(service, scope.clone(), recording, budget, false, None)?;
    let root = native_path(&work.selection_root)?;
    if !queue::advance(db, work, "copying")
        .await
        .map_err(storage_error)?
    {
        return Ok(None);
    }
    if wanted_size > budget {
        return Err(AudioError::AudioLinkStorageUnavailable);
    }
    let token = Uuid::new_v4();
    if !queue::journal_stage(db, work, token)
        .await
        .map_err(storage_error)?
    {
        return Ok(None);
    }
    let digest = work.sha256.clone();
    let scan_duration = u64::try_from(work.duration_ms).map_err(storage_error)?;
    let reader = job.0.clone();
    let (staging, audio, duration) = tauri::async_runtime::spawn_blocking(move || {
        let staging = Staging::create(directory, token).map_err(storage_error)?;
        let audio = staging
            .audio_path(&source)
            .ok_or(AudioError::AudioFormatUnsupported)?;
        let duration = prepare(
            &audio,
            &source,
            &root,
            Check {
                bytes: wanted_size,
                digest: &digest,
                expected,
                scan_duration,
            },
            &reader,
        )?;
        Ok::<_, AudioError>((staging, audio, duration))
    })
    .await
    .map_err(storage_error)??;
    let metadata = Metadata::prepare_for_file(auth, scope, &target, &audio).await;
    if !queue::advance(db, work, "committing")
        .await
        .map_err(storage_error)?
    {
        return Ok(None);
    }
    let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
    if profile.device != scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    job.check_commit_budget(&mut profile, &audio).await?;
    job.advance(Phase::Committing)?;
    let origin = CommitOrigin {
        upgrade,
        local_import: Some(LocalImportOrigin {
            job_id: work.job_id.clone(),
            file_key: work.file_key.clone(),
            attempt: work.attempts,
            offer_to_storage: work.offer_to_storage,
            declared_origin: work.declared_origin.clone(),
            size: work.size_bytes,
            digest: work.sha256.clone(),
        }),
        ..CommitOrigin::default()
    };
    let outcome = profile
        .commit_managed(recording, target.title, &audio, duration, &metadata, origin)
        .await;
    job.finish(&outcome.as_ref().map(|_| ()).map_err(|error| *error));
    drop(staging);
    outcome.map(|asset| Some(asset.asset_id))
}

struct Check<'a> {
    bytes: u64,
    digest: &'a [u8],
    expected: u64,
    scan_duration: u64,
}

fn prepare(
    audio: &Path,
    source: &Path,
    root: &Path,
    check: Check<'_>,
    job: &Job,
) -> Result<i64, AudioError> {
    use meowwave_native_music::local_audio_scan::{copy_for_import, Issue};
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(audio)
        .map_err(storage_error)?;
    let copied = copy_for_import(source, root, check.bytes, check.digest, &mut output, || {
        !job.progress(0)
    });
    if !job.progress(check.bytes) {
        return Err(AudioError::DownloadCanceled);
    }
    copied.map_err(|error| match error {
        Issue::Missing => AudioError::FileMissing,
        Issue::Changed | Issue::UnsafePath => AudioError::DownloadIdentityMismatch,
        _ => AudioError::AudioLinkStorageUnavailable,
    })?;
    output.sync_all().map_err(storage_error)?;
    drop(output);
    let duration = inspect(audio, check.expected)?;
    check_duration(duration, check.scan_duration)
}
