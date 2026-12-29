mod bulk_import;
mod cancel_all;
mod flac_refresh;
mod interrupted;
pub(super) mod inventory;
mod job_run;
mod storage_wait;
mod upgrade;
use job_run::JobRun;
use storage_wait::{commit_shared_audio, run, STORAGE_WAIT_POLL};

use crate::library::local_profile::{profile_scope, ProfileScope};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};

use uuid::Uuid;

use super::{models::DownloadAttempt, DownloadItem, DownloadStatus, Phase};
use crate::{
    audio::AudioError,
    {
        auth::AuthClient,
        library::local_audio::{layout::Metadata, LocalAudioProfile},
    },
};

#[derive(Default)]
pub(crate) struct DownloadService {
    active: Mutex<Option<Arc<Job>>>,
    maintenance: tokio::sync::Mutex<()>,
    cancel_generation: AtomicU64,
    flac_scan: Mutex<flac_refresh::Scan>,
    recovery_retry: Mutex<std::collections::HashMap<std::path::PathBuf, std::time::Instant>>,
}

struct Job {
    scope: ProfileScope,
    state: Mutex<DownloadStatus>,
    byte_budget: u64,
    automatic: bool,
    upgrade: Option<crate::library::local_audio::managed::QualityUpgrade>,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, AudioError> {
    mutex.lock().map_err(|_| AudioError::AudioUnavailable)
}

fn running(phase: Phase) -> bool {
    matches!(
        phase,
        Phase::Resolving
            | Phase::Waiting
            | Phase::Downloading
            | Phase::Verifying
            | Phase::Committing
    )
}

async fn scope(auth: &AuthClient) -> Result<ProfileScope, AudioError> {
    profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)
}

impl DownloadService {
    pub(crate) fn committing(&self) -> bool {
        self.active
            .lock()
            .ok()
            .and_then(|active| {
                active
                    .as_ref()
                    .and_then(|job| lock(&job.state).ok().map(|state| state.phase))
            })
            .is_some_and(|phase| phase == Phase::Committing)
    }

    pub(crate) fn maintenance_guard(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        self.maintenance.try_lock().ok()
    }

    pub(super) async fn start(
        &self,
        auth: &AuthClient,
        recording: Uuid,
        youtube_id: Option<&str>,
        ignore_duration: bool,
    ) -> Result<(), AudioError> {
        self.start_scoped(auth, recording, None, false, youtube_id, ignore_duration)
            .await
    }

    pub(crate) async fn reconcile_likes(
        &self,
        auth: &AuthClient,
        allow_auto: bool,
    ) -> Result<bool, AudioError> {
        use crate::library::local_audio::auto_download;
        if self.recover_interrupted(auth).await? {
            return Ok(true);
        }
        if bulk_import::process(self, auth).await? || local_file::process_next(self, auth).await? {
            return Ok(true);
        }
        let generation = self.cancel_generation.load(Ordering::Acquire);
        if let Some(candidate) = auto_download::next_manual(auth).await? {
            if generation != self.cancel_generation.load(Ordering::Acquire) {
                return Ok(false);
            }
            let result = self
                .start_scoped(
                    auth,
                    candidate.recording,
                    Some(&candidate),
                    false,
                    candidate.youtube_id.as_deref(),
                    candidate.ignore_duration,
                )
                .await;
            if generation == self.cancel_generation.load(Ordering::Acquire) {
                auto_download::finish_manual(auth, &candidate, &result).await?;
            }
            return result.map(|()| true);
        }
        if !allow_auto {
            return Ok(false);
        }
        let Some(candidate) = auto_download::next(auth).await? else {
            return self.refresh_flac(auth).await;
        };
        if generation != self.cancel_generation.load(Ordering::Acquire) {
            return Ok(false);
        }
        let result = self
            .start_scoped(
                auth,
                candidate.recording,
                Some(&candidate),
                true,
                None,
                false,
            )
            .await;
        if generation == self.cancel_generation.load(Ordering::Acquire) {
            auto_download::finish(auth, &candidate, &result).await?;
        }
        result.map(|()| true)
    }

    async fn start_scoped(
        &self,
        auth: &AuthClient,
        recording: Uuid,
        expected: Option<&crate::library::local_audio::auto_download::Candidate>,
        automatic: bool,
        youtube_id: Option<&str>,
        ignore_duration: bool,
    ) -> Result<(), AudioError> {
        if youtube_id.is_some_and(|id| !crate::music::MusicProvider::Youtube.valid_id(id)) {
            return Err(AudioError::ExternalSourceMissing);
        }
        let _lease = self
            .maintenance
            .try_lock()
            .map_err(|_| AudioError::DownloadBusy)?;
        let scope = scope(auth).await?;
        if expected.is_some_and(|candidate| candidate.scope != scope) {
            return Err(AudioError::AudioProfileUnavailable);
        }
        let discovery_id = expected.and_then(|candidate| candidate.discovery_id.as_deref());
        let (ready_size, byte_budget, operation_id) = {
            let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
            if profile.device != scope.device {
                return Err(AudioError::AudioProfileUnavailable);
            }
            if profile.has_pending_file().await? {
                return Err(AudioError::DownloadBusy);
            }
            if let Some((asset, _)) = profile
                .verified_managed_for_download(recording, discovery_id)
                .await?
            {
                let size = asset.size_bytes as u64;
                profile
                    .acknowledge_ready_download(recording, &asset)
                    .await?;
                (Some(size), size, None)
            } else if automatic {
                (
                    None,
                    profile.auto_download_capacity(recording, 2).await?,
                    expected.and_then(|candidate| candidate.storage_operation.clone()),
                )
            } else {
                let operation_id = if let Some(op) =
                    expected.and_then(|candidate| candidate.storage_operation.as_ref())
                {
                    op.clone()
                } else {
                    profile
                        .request_storage_download(
                            recording,
                            youtube_id.map(|id| (id, ignore_duration)),
                        )
                        .await?
                };
                let directory = profile.managed_directory()?;
                std::fs::create_dir_all(&directory)
                    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
                let budget = crate::library::local_audio::auto_download::free_bytes(&directory)
                    .unwrap_or(0)
                    / 2;
                (None, budget, Some(operation_id))
            }
        };
        if byte_budget == 0 {
            return Err(AudioError::AudioUnavailable);
        }
        let job = local_file::begin_job(self, scope, recording, byte_budget, automatic, None)?;
        let result = if let Some(size) = ready_size {
            if job.progress(size) {
                job.advance(Phase::Committing)
            } else {
                Err(AudioError::DownloadCanceled)
            }
        } else {
            run(auth, &job, recording, operation_id.as_deref()).await
        };
        if expected.is_none() && operation_id.is_some() {
            let candidate = crate::library::local_audio::auto_download::Candidate {
                scope: job.scope.clone(),
                recording,
                discovery_id: None,
                youtube_id: youtube_id.map(str::to_owned),
                ignore_duration,
                storage_operation: operation_id,
            };
            let finish = crate::library::local_audio::auto_download::finish_manual(
                auth, &candidate, &result,
            )
            .await;
            if let Err(error) = finish {
                job.finish(&Err(error));
                return Err(error);
            }
        }
        job.finish(&result);
        result
    }

    pub(super) async fn status(
        &self,
        auth: &AuthClient,
    ) -> Result<Option<DownloadStatus>, AudioError> {
        let scope = scope(auth).await?;
        let active = lock(&self.active)?.clone();
        if let Some(job) = active.as_ref().filter(|job| job.scope == scope) {
            let status = lock(&job.state)?.clone();
            if status.phase == Phase::Failed
                && job.upgrade.is_none()
                && matches!(
                    status.attempt.as_ref(),
                    Some(DownloadAttempt::Storage | DownloadAttempt::StorageProvider { .. })
                )
            {
                let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
                if profile.device == scope.device {
                    if let Some((asset, _)) = profile
                        .verified_managed_for_download(status.recording_id, None)
                        .await?
                    {
                        profile
                            .acknowledge_ready_download(status.recording_id, &asset)
                            .await?;
                        let mut active = lock(&self.active)?;
                        if active
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, job))
                        {
                            *active = None;
                        }
                        return Ok(None);
                    }
                }
            }
            // Durable queue rows supply fresh scoped progress between local
            // transfer attempts. Do not retain a ghost active row after the
            // user discards its pending local intent.
            if status.phase == Phase::Deferred && job.upgrade.is_none() {
                return Ok(None);
            }
            return Ok(Some(status));
        }
        Ok(None)
    }

    pub(super) async fn cancel(
        &self,
        auth: &AuthClient,
        recording: Uuid,
    ) -> Result<bool, AudioError> {
        let scope = scope(auth).await?;
        let active = lock(&self.active)?;
        let Some(job) = active.as_ref().filter(|job| job.scope == scope) else {
            return Ok(false);
        };
        let mut state = lock(&job.state)?;
        if state.recording_id != recording
            || !matches!(
                state.phase,
                Phase::Resolving | Phase::Waiting | Phase::Downloading | Phase::Verifying
            )
        {
            return Ok(false);
        }
        state.phase = Phase::Canceled;
        Ok(true)
    }
}

pub(super) mod local_file;

pub(crate) fn inspect(path: &Path, expected_ms: u64) -> Result<i64, AudioError> {
    inspect_with_duration(path, Some(expected_ms))
}

pub(crate) fn inspect_with_duration(
    path: &Path,
    expected_ms: Option<u64>,
) -> Result<i64, AudioError> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::HSTRING,
        Media::Core::MediaSource,
        Storage::StorageFile,
        Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    };

    let failure = |stage: &'static str| {
        move |error: windows::core::Error| {
            meowwave_native_music::search_trace::event(
                "winrt_audio_inspection_failed",
                || serde_json::json!({"stage":stage,"hresult":format!("0x{:08X}",error.code().0 as u32)}),
            );
            AudioError::AudioFormatUnsupported
        }
    };
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(failure("initialize"))?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    let _apartment = Apartment;
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from_wide(&wide))
        .and_then(|pending| pending.join())
        .map_err(failure("storage_file"))?;
    let source = MediaSource::CreateFromStorageFile(&file).map_err(failure("media_source"))?;
    let result = source
        .OpenAsync()
        .and_then(|pending| pending.join())
        .map_err(failure("open_source"))
        .and_then(|_| {
            source
                .Duration()
                .and_then(|duration| duration.Value())
                .map_err(failure("duration"))
        });
    let _ = source.Close();
    let actual = result?.Duration / 10_000;
    validate_duration(actual, expected_ms)
}

fn validate_duration(actual: i64, expected_ms: Option<u64>) -> Result<i64, AudioError> {
    match expected_ms {
        Some(expected) => check_duration(actual, expected),
        None if (1..=1_205_000).contains(&actual) => Ok(actual),
        None => Err(AudioError::DownloadIdentityMismatch),
    }
}

fn expected_duration(catalog: Option<u64>, observed: Option<u64>) -> Option<u64> {
    catalog
        .or(observed)
        .filter(|value| (1..=1_200_000).contains(value))
}

fn check_duration(actual: i64, expected: u64) -> Result<i64, AudioError> {
    // Permit small container/encoder padding differences, never a different length.
    if actual <= 0 || actual > 1_205_000 || (actual as u64).abs_diff(expected) > 5_000 {
        eprintln!(
            "meowwave: download duration mismatch: expected {expected} ms, actual {actual} ms"
        );
        return Err(AudioError::DownloadIdentityMismatch);
    }
    Ok(actual)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_source_duration_fills_missing_catalog_duration_only() {
        assert_eq!(expected_duration(None, Some(180_000)), Some(180_000));
        assert_eq!(
            expected_duration(Some(200_000), Some(180_000)),
            Some(200_000)
        );
        assert_eq!(expected_duration(None, None), None);
        assert_eq!(expected_duration(None, Some(0)), None);
    }

    #[test]
    fn validates_duration_with_small_padding_tolerance() {
        assert_eq!(check_duration(180_500, 180_000), Ok(180_500));
        assert_eq!(
            check_duration(200_000, 180_000),
            Err(AudioError::DownloadIdentityMismatch)
        );
        assert!(check_duration(0, 180_000).is_err());
    }

    #[test]
    fn manual_duration_override_keeps_absolute_limits() {
        assert_eq!(validate_duration(240_000, None), Ok(240_000));
        assert_eq!(
            validate_duration(240_000, Some(180_000)),
            Err(AudioError::DownloadIdentityMismatch)
        );
        assert!(validate_duration(0, None).is_err());
        assert!(validate_duration(1_205_001, None).is_err());
    }
}
