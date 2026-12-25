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
        let digest = asset
            .sha256
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let shared =
            crate::library::catalog::storage::ready_digest(auth, &scope, recording).await?;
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
        let result = if shared.is_some() {
            improve_shared(auth, &job, recording, digest).await
        } else {
            // Transitional local-only baseline; remove with the remaining
            // direct client loaders in stage 8.
            legacy_upgrade(auth, &job, recording).await
        };
        job.finish(&result);
        result
    }
}

async fn legacy_upgrade(
    auth: &AuthClient,
    job: &Arc<Job>,
    recording: Uuid,
) -> Result<(), AudioError> {
    let (known, search) = load_playback_sources(auth, recording)
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    let result = if search.is_some() {
        sources::acquire(auth, job, Vec::new(), search).await
    } else {
        sources::acquire(auth, job, known, None).await
    };
    result.map_err(|error| {
        if sources::retry_source(error) {
            AudioError::DownloadNoBetterQuality
        } else {
            error
        }
    })
}

async fn improve_shared(
    auth: &AuthClient,
    job: &Arc<Job>,
    recording: Uuid,
    digest: String,
) -> Result<(), AudioError> {
    use crate::library::catalog::storage;
    let mut excluded = vec![digest];
    let mut request: Option<String> = None;
    // Improvement jobs have background priority. Timeout means only that
    // the client stopped waiting, not that the Server found no better audio.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
    loop {
        job.attempt(Phase::Waiting, Some(DownloadAttempt::Storage))?;
        if scope(auth).await? != job.scope {
            return Err(AudioError::AudioProfileUnavailable);
        }
        if let Some(shared) = storage::fetch_excluding(
            auth,
            recording,
            job.byte_budget,
            Some(&job.scope),
            &excluded,
            |bytes| job.advance(Phase::Downloading).is_ok() && job.transfer_progress(bytes),
        )
        .await?
        {
            job.advance(Phase::Verifying)?;
            match compare(job, &shared.audio.path).await {
                Ok(_) => return commit_shared_audio(auth, job, shared).await,
                Err(AudioError::DownloadNoBetterQuality) => excluded.push(shared.digest),
                Err(error) => return Err(error),
            }
        }
        job.advance(Phase::Waiting)?;
        {
            let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
            if profile.device != job.scope.device {
                return Err(AudioError::AudioProfileUnavailable);
            }
            if let Some(op_id) = &request {
                if profile.storage_improvement_conflicted(op_id).await? {
                    return Err(AudioError::ExternalAudioUnavailable);
                }
            } else {
                job.advance(Phase::Waiting)?;
                request = Some(profile.request_storage_improvement(recording).await?);
            }
        }
        if let Some(op_id) = &request {
            if let Some(status) = storage::improvement_status(auth, &job.scope, op_id).await? {
                if let Some(error) = terminal_error(&status.status, status.error_code.as_deref()) {
                    return Err(error);
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(AudioError::DownloadStoragePending);
        }
        tokio::time::sleep(STORAGE_WAIT_POLL).await;
    }
}

fn terminal_error(status: &str, code: Option<&str>) -> Option<AudioError> {
    match (status, code) {
        ("failed", Some("NO_BETTER_QUALITY")) => Some(AudioError::DownloadNoBetterQuality),
        ("failed", Some("AUTH_REQUIRED")) => {
            Some(AudioError::ExternalProviderAuthenticationRequired)
        }
        ("failed", _) => Some(AudioError::ExternalAudioUnavailable),
        ("cancelled", _) => Some(AudioError::DownloadCanceled),
        // Completed is not a local replacement: only independently verified
        // bytes prove the managed file was successfully committed.
        _ => None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_terminal_server_result_can_report_no_better_quality() {
        for active in ["queued", "running", "retry", "completed"] {
            assert_eq!(terminal_error(active, Some("NO_BETTER_QUALITY")), None);
        }
        assert_eq!(
            terminal_error("failed", Some("NO_BETTER_QUALITY")),
            Some(AudioError::DownloadNoBetterQuality)
        );
        assert_eq!(
            terminal_error("failed", Some("AUTH_REQUIRED")),
            Some(AudioError::ExternalProviderAuthenticationRequired)
        );
        assert_eq!(
            terminal_error("cancelled", None),
            Some(AudioError::DownloadCanceled)
        );
    }
}
