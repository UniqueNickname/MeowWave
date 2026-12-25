mod bulk_import;
pub(super) mod inventory;
mod job_run;
mod upgrade;
use job_run::JobRun;

use crate::library::local_profile::{profile_scope, ProfileScope};
use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use uuid::Uuid;

use super::{models::DownloadAttempt, DownloadItem, DownloadStatus, Phase};
use crate::{
    audio::AudioError,
    {
        auth::AuthClient,
        library::{
            catalog::external::load_playback_sources,
            local_audio::{layout::Metadata, LocalAudioProfile},
        },
    },
};

#[derive(Default)]
pub(crate) struct DownloadService {
    active: Mutex<Option<Arc<Job>>>,
    maintenance: tokio::sync::Mutex<()>,
}

struct Job {
    statistics_id: Uuid,
    scope: ProfileScope,
    state: Mutex<DownloadStatus>,
    byte_budget: u64,
    automatic: bool,
    ignore_duration: bool,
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
        if bulk_import::process(self, auth).await? || local_file::process_next(self, auth).await? {
            return Ok(true);
        }
        if let Some(candidate) = auto_download::next_manual(auth).await? {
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
            auto_download::finish_manual(auth, &candidate, &result).await?;
            return result.map(|()| true);
        }
        if !allow_auto {
            return Ok(false);
        }
        let Some(candidate) = auto_download::next(auth).await? else {
            return Ok(false);
        };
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
        auto_download::finish(auth, &candidate, &result).await?;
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
        let (ready_size, byte_budget) = {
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
                (Some(size), size)
            } else if automatic {
                (None, profile.auto_download_capacity(recording, 2).await?)
            } else {
                profile.request_storage_audio(&[recording]).await?;
                let directory = profile.managed_directory()?;
                std::fs::create_dir_all(&directory)
                    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
                let budget = crate::library::local_audio::auto_download::free_bytes(&directory)
                    .unwrap_or(0)
                    / 2;
                (None, budget)
            }
        };
        if byte_budget == 0 {
            return Err(AudioError::AudioUnavailable);
        }
        let job = local_file::begin_job(
            self,
            scope,
            recording,
            byte_budget,
            automatic,
            youtube_id.is_some() && ignore_duration,
            None,
        )?;
        let result = if let Some(size) = ready_size {
            if job.progress(size) {
                job.advance(Phase::Committing)
            } else {
                Err(AudioError::DownloadCanceled)
            }
        } else {
            run(auth, &job, recording, youtube_id).await
        };
        if result.is_ok() && youtube_id.is_some() && expected.is_none() {
            // A direct manual retry also fulfills any earlier provider intent.
            let candidate = crate::library::local_audio::auto_download::Candidate {
                scope: job.scope.clone(),
                recording,
                discovery_id: None,
                youtube_id: None,
                ignore_duration: false,
            };
            let _ = crate::library::local_audio::auto_download::finish_manual(
                auth, &candidate, &result,
            )
            .await;
        }
        job.finish(&result);
        result
    }

    pub(super) async fn status(
        &self,
        auth: &AuthClient,
    ) -> Result<Option<DownloadStatus>, AudioError> {
        let scope = scope(auth).await?;
        let active = lock(&self.active)?;
        if let Some(job) = active.as_ref().filter(|job| job.scope == scope) {
            return Ok(Some(lock(&job.state)?.clone()));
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

// Storage may still be fetching the file; wait a bounded time before
// falling back to a direct client download.
const STORAGE_WAIT_POLL: Duration = Duration::from_secs(5);
const STORAGE_WAIT_TIMEOUT: Duration = Duration::from_secs(120);

async fn fetch_storage_audio(
    auth: &AuthClient,
    job: &Arc<Job>,
    recording: Uuid,
) -> Result<Option<crate::library::catalog::storage::SharedAudio>, AudioError> {
    crate::library::catalog::storage::fetch(auth, recording, job.byte_budget, |bytes| {
        job.transfer_progress(bytes)
    })
    .await
}

async fn commit_shared_audio(
    auth: &AuthClient,
    job: &Arc<Job>,
    shared: crate::library::catalog::storage::SharedAudio,
) -> Result<(), AudioError> {
    if shared.scope != job.scope {
        return Err(AudioError::AudioProfileUnavailable);
    }
    job.advance(Phase::Verifying)?;
    let metadata = Metadata::prepare(
        auth,
        &job.scope,
        shared.recording,
        shared.artist.as_deref(),
        &shared.audio.path,
    )
    .await;
    let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
    if profile.device != job.scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    job.check_commit_budget(&mut profile, &shared.audio.path)
        .await?;
    job.advance(Phase::Committing)?;
    profile
        .commit_managed(
            job.upgrade
                .as_ref()
                .map_or(shared.recording, |target| target.recording),
            shared.title,
            &shared.audio.path,
            shared.duration_ms,
            &metadata,
            crate::library::local_audio::managed::CommitOrigin {
                upgrade: job.upgrade.clone(),
                ..crate::library::local_audio::managed::CommitOrigin::new(shared.provenance)
            },
        )
        .await?;
    Ok(())
}

async fn run(
    auth: &AuthClient,
    job: &Arc<Job>,
    recording: Uuid,
    youtube_id: Option<&str>,
) -> Result<(), AudioError> {
    job.attempt(Phase::Resolving, Some(DownloadAttempt::Storage))?;
    if let Some(shared) = fetch_storage_audio(auth, job, recording).await? {
        return commit_shared_audio(auth, job, shared).await;
    }
    job.attempt(Phase::Waiting, Some(DownloadAttempt::Storage))?;
    let deadline = tokio::time::Instant::now() + STORAGE_WAIT_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(STORAGE_WAIT_POLL).await;
        if lock(&job.state)?.phase == Phase::Canceled {
            return Err(AudioError::DownloadCanceled);
        }
        if let Some(shared) = fetch_storage_audio(auth, job, recording).await? {
            return commit_shared_audio(auth, job, shared).await;
        }
    }
    job.attempt(Phase::Resolving, None)?;
    if let Some(id) = youtube_id {
        let source = crate::library::catalog::external::manual_youtube_source(auth, recording, id)
            .await
            .map_err(|_| AudioError::ExternalAudioUnavailable)?;
        return sources::download(auth, job, vec![source], true).await;
    }
    let (sources, search) = load_playback_sources(auth, recording).await.map_err(|_| {
        eprintln!("meowwave: catalog source resolution failed");
        AudioError::ExternalAudioUnavailable
    })?;
    sources::acquire(auth, job, sources, search).await
}

pub(super) mod local_file;
mod sources;

pub(crate) fn inspect(path: &Path, expected_ms: u64) -> Result<i64, AudioError> {
    inspect_with_duration(path, Some(expected_ms))
}

fn inspect_download_task(
    path: std::path::PathBuf,
    trace: Option<&meowwave_native_music::search_trace::SearchTrace>,
) -> impl FnOnce() -> Result<i64, AudioError> + Send + 'static {
    let trace = trace.cloned();
    move || {
        meowwave_native_music::search_trace::scoped(trace.as_ref(), || {
            inspect_with_duration(&path, None)
        })
    }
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
