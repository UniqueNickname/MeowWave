//! Explicit quality improvement: never evict the current file to search.
use super::*;
use crate::library::local_audio::managed::{measure_quality, QualityUpgrade};
use meowwave_native_music::audio_provenance::MeasuredAudio;

impl DownloadService {
    pub(crate) async fn upgrade(
        &self,
        auth: &AuthClient,
        recording: Uuid,
    ) -> Result<(), AudioError> {
        let _lease = self
            .maintenance
            .try_lock()
            .map_err(|_| AudioError::DownloadBusy)?;
        let scope = scope(auth).await?;
        let (asset, path, budget) = {
            let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
            if profile.device != scope.device || profile.has_pending_file().await? {
                return Err(AudioError::DownloadBusy);
            }
            let (asset, path) = profile
                .verified_managed(recording)
                .await?
                .ok_or(AudioError::FileMissing)?;
            let directory = profile.managed_directory()?;
            let budget =
                crate::library::local_audio::auto_download::free_bytes(&directory).unwrap_or(0) / 2;
            (asset, path, budget)
        };
        let quality = tauri::async_runtime::spawn_blocking(move || measure_quality(&path))
            .await
            .map_err(|_| AudioError::DownloadQualityUnknown)?
            .ok_or(AudioError::DownloadQualityUnknown)?;
        if budget == 0 {
            return Err(AudioError::AudioUnavailable);
        }
        let ready_only = crate::storage_delivery::ready_only();
        let (known, search) = if ready_only {
            (Vec::new(), None)
        } else {
            load_playback_sources(auth, recording)
                .await
                .map_err(|_| AudioError::ExternalAudioUnavailable)?
        };
        let job = local_file::begin_job(
            self,
            scope,
            recording,
            budget,
            false,
            false,
            Some(QualityUpgrade {
                recording,
                asset_id: asset.asset_id,
                quality,
            }),
        )?;
        // In ready-only mode compare the verified Storage copy against the
        // current local asset. Legacy mode preserves its previous behavior.
        let result = if ready_only {
            super::run(auth, &job, recording, None).await
        } else if search.is_some() {
            sources::acquire(auth, &job, Vec::new(), search).await
        } else {
            sources::acquire(auth, &job, known, None).await
        };
        let result = result.map_err(|error| {
            if sources::retry_source(error) {
                AudioError::DownloadNoBetterQuality
            } else {
                error
            }
        });
        job.finish(&result);
        result
    }
}

pub(super) async fn compare(job: &Job, path: &Path) -> Result<Option<MeasuredAudio>, AudioError> {
    let Some(baseline) = &job.upgrade else {
        return Ok(None);
    };
    let path = path.to_owned();
    let measured = tauri::async_runtime::spawn_blocking(move || measure_quality(&path))
        .await
        .map_err(|_| AudioError::DownloadNoBetterQuality)?
        .ok_or(AudioError::DownloadNoBetterQuality)?;
    if meowwave_native_music::audio_quality::strictly_better(&baseline.quality, &measured) {
        Ok(Some(measured))
    } else {
        Err(AudioError::DownloadNoBetterQuality)
    }
}
