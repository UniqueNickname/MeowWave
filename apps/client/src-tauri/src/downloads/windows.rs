use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

use uuid::Uuid;

use super::{DownloadItem, DownloadStatus, Phase};
use crate::{
    audio::AudioError,
    auth::{
        catalog::external::{profile_scope, resolve_sources, ProfileScope},
        local_audio::{layout::Metadata, LocalAudioProfile},
        AuthClient,
    },
    music::MusicError,
};

#[derive(Default)]
pub(crate) struct DownloadService {
    active: Mutex<Option<Arc<Job>>>,
    maintenance: tokio::sync::Mutex<()>,
}

struct Job {
    scope: ProfileScope,
    state: Mutex<DownloadStatus>,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, AudioError> {
    mutex.lock().map_err(|_| AudioError::AudioUnavailable)
}

fn running(phase: Phase) -> bool {
    matches!(
        phase,
        Phase::Resolving | Phase::Downloading | Phase::Verifying | Phase::Committing
    )
}

impl Job {
    fn advance(&self, phase: Phase) -> Result<(), AudioError> {
        let mut state = lock(&self.state)?;
        if state.phase == Phase::Canceled {
            return Err(AudioError::DownloadCanceled);
        }
        state.phase = phase;
        Ok(())
    }

    fn progress(&self, bytes: u64) -> bool {
        lock(&self.state).is_ok_and(|mut state| {
            if state.phase == Phase::Canceled {
                return false;
            }
            state.bytes = bytes;
            true
        })
    }

    fn finish(&self, result: &Result<(), AudioError>) {
        if let Ok(mut state) = lock(&self.state) {
            if state.phase == Phase::Canceled {
                return;
            }
            match result {
                Ok(()) => state.phase = Phase::Ready,
                Err(error) => {
                    state.phase = Phase::Failed;
                    state.error = Some(*error);
                }
            }
        }
    }
}

async fn scope(auth: &AuthClient) -> Result<ProfileScope, AudioError> {
    profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)
}

impl DownloadService {
    pub(crate) fn maintenance_guard(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        self.maintenance.try_lock().ok()
    }

    pub(super) async fn start(&self, auth: &AuthClient, recording: Uuid) -> Result<(), AudioError> {
        self.start_scoped(auth, recording, None, false).await
    }

    pub(crate) async fn reconcile_likes(&self, auth: &AuthClient) -> Result<(), AudioError> {
        use crate::auth::local_audio::auto_download;
        if let Some(candidate) = auto_download::next_manual(auth).await? {
            let result = self
                .start_scoped(auth, candidate.recording, Some(&candidate.scope), false)
                .await;
            auto_download::finish_manual(auth, &candidate, &result).await?;
            return result;
        }
        let Some(candidate) = auto_download::next(auth).await? else {
            return Ok(());
        };
        let result = self
            .start_scoped(auth, candidate.recording, Some(&candidate.scope), true)
            .await;
        auto_download::finish(auth, &candidate, &result).await?;
        result
    }

    async fn start_scoped(
        &self,
        auth: &AuthClient,
        recording: Uuid,
        expected: Option<&ProfileScope>,
        automatic: bool,
    ) -> Result<(), AudioError> {
        let _lease = self
            .maintenance
            .try_lock()
            .map_err(|_| AudioError::DownloadBusy)?;
        let scope = scope(auth).await?;
        if expected.is_some_and(|expected| expected != &scope) {
            return Err(AudioError::AudioProfileUnavailable);
        }
        if automatic {
            let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
            if profile.device != scope.device {
                return Err(AudioError::AudioProfileUnavailable);
            }
            // A transient budget or policy restriction is not a user cancellation.
            if !profile.auto_download_allowed(recording).await? {
                return Err(AudioError::AudioUnavailable);
            }
        }
        let job = Arc::new(Job {
            scope,
            state: Mutex::new(DownloadStatus {
                recording_id: recording,
                phase: Phase::Resolving,
                bytes: 0,
                error: None,
            }),
        });
        {
            let mut active = lock(&self.active)?;
            if let Some(previous) = &*active {
                // A canceled worker still owns its lease until it has reaped yt-dlp.
                if Arc::strong_count(previous) > 1 || running(lock(&previous.state)?.phase) {
                    return Err(AudioError::DownloadBusy);
                }
            }
            *active = Some(job.clone());
        }
        let result = run(auth, &job, recording).await;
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
                Phase::Resolving | Phase::Downloading | Phase::Verifying
            )
        {
            return Ok(false);
        }
        state.phase = Phase::Canceled;
        Ok(true)
    }
}

async fn run(auth: &AuthClient, job: &Arc<Job>, recording: Uuid) -> Result<(), AudioError> {
    {
        let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
        if profile.device != job.scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        if let Some((asset, _)) = profile.verified_managed(recording).await? {
            if !job.progress(asset.size_bytes as u64) {
                return Err(AudioError::DownloadCanceled);
            }
            job.advance(Phase::Committing)?;
            return Ok(());
        }
    }
    if let Some(shared) =
        crate::auth::catalog::storage::fetch(auth, recording, |bytes| job.progress(bytes)).await?
    {
        if shared.scope != job.scope {
            return Err(AudioError::AudioProfileUnavailable);
        }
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
        job.advance(Phase::Committing)?;
        profile
            .commit_managed(
                shared.recording,
                shared.title,
                &shared.audio.path,
                shared.duration_ms,
                &metadata,
                None,
            )
            .await?;
        return Ok(());
    }
    job.advance(Phase::Resolving)?;
    let sources = resolve_sources(auth, recording).await.map_err(|_| {
        eprintln!("meowwave: catalog source resolution failed");
        AudioError::ExternalAudioUnavailable
    })?;
    let mut last_error = AudioError::ExternalSourceMissing;
    for resolved in sources {
        if resolved.scope != job.scope {
            return Err(AudioError::AudioProfileUnavailable);
        }
        let (directory, expected) = {
            let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
            if profile.device != job.scope.device {
                return Err(AudioError::AudioProfileUnavailable);
            }
            if let Some((asset, _)) = profile.verified_managed(resolved.recording).await? {
                if !job.progress(asset.size_bytes as u64) {
                    return Err(AudioError::DownloadCanceled);
                }
                job.advance(Phase::Committing)?;
                return Ok(());
            }
            let observed = profile
                .observed_duration(resolved.source.provider, &resolved.source.external_key)
                .await?;
            let Some(expected) = expected_duration(resolved.duration_ms, observed) else {
                eprintln!("meowwave: download rejected: no valid duration for source");
                last_error = AudioError::DownloadIdentityMismatch;
                continue;
            };
            (profile.managed_directory()?, expected)
        };
        std::fs::create_dir_all(&directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        job.advance(Phase::Downloading)?;
        if !job.progress(0) {
            return Err(AudioError::DownloadCanceled);
        }
        let worker = job.clone();
        let source = resolved.source;
        let provider = source.provider;
        let external_key = source.external_key.clone();
        let title_hint = resolved.title.clone();
        let prepared = tauri::async_runtime::spawn_blocking(move || {
            source.provider.prepare_download(
                &source.external_key,
                &title_hint,
                &directory,
                |bytes| worker.progress(bytes),
            )
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
        job.advance(Phase::Verifying)?;
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                eprintln!("meowwave: {} download failed: {error:?}", provider.as_str());
                last_error = match error {
                    MusicError::ProviderUnavailable => AudioError::ExternalProviderUnavailable,
                    _ => AudioError::ExternalAudioUnavailable,
                };
                continue;
            }
        };
        let path = prepared.path.clone();
        let duration = tauri::async_runtime::spawn_blocking(move || inspect(&path, expected))
            .await
            .map_err(|_| AudioError::AudioFormatUnsupported)?;
        let duration = match duration {
            Ok(duration) => duration,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        let metadata = Metadata::prepare(
            auth,
            &job.scope,
            resolved.recording,
            resolved.artist.as_deref(),
            &prepared.path,
        )
        .await;
        let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
        if profile.device != job.scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        job.advance(Phase::Committing)?;
        profile
            .commit_managed(
                resolved.recording,
                resolved.title.clone(),
                &prepared.path,
                duration,
                &metadata,
                Some(crate::auth::catalog::external::SourceInput {
                    provider,
                    external_key: external_key.clone(),
                }),
            )
            .await?;
        drop(profile);
        let _ = crate::auth::catalog::observations::enqueue(
            auth,
            &job.scope,
            provider,
            &external_key,
            &resolved.title,
            u64::try_from(duration).ok(),
        )
        .await;
        return Ok(());
    }
    Err(last_error)
}

pub(crate) fn inspect(path: &Path, expected_ms: u64) -> Result<i64, AudioError> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::HSTRING,
        Media::Core::MediaSource,
        Storage::StorageFile,
        Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    };

    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
        .map_err(|_| AudioError::AudioFormatUnsupported)?;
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
        .map_err(|_| AudioError::AudioFormatUnsupported)?;
    let source = MediaSource::CreateFromStorageFile(&file)
        .map_err(|_| AudioError::AudioFormatUnsupported)?;
    let result = source
        .OpenAsync()
        .and_then(|pending| pending.join())
        .and_then(|_| source.Duration())
        .and_then(|duration| duration.Value())
        .map_err(|_| AudioError::AudioFormatUnsupported);
    let _ = source.Close();
    let actual = result?.Duration / 10_000;
    check_duration(actual, expected_ms)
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

pub(super) async fn list(auth: &AuthClient) -> Result<Vec<DownloadItem>, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let assets = profile.managed_list().await?;
    let mut items = Vec::with_capacity(assets.len());
    for asset in assets {
        let display = profile.download_display(&asset.recording_id).await;
        items.push(DownloadItem {
            recording_id: asset.recording_id,
            title: display.title.unwrap_or(asset.title),
            size_bytes: asset.size_bytes,
            duration_ms: asset.duration_ms,
            saved_at: asset.saved_at,
            artist: display.artist,
            album: display.album,
            artwork_key: display.artwork_key,
            artist_artwork_url: display.artist_artwork_url,
            recovery_query: display.recovery_query,
            identity_keys: display.identity_keys,
            discovery_track_id: display.discovery_track_id,
            discovery_artist_id: display.discovery_artist_id,
            discovery_album_id: display.discovery_album_id,
        });
    }
    Ok(items)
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
}
