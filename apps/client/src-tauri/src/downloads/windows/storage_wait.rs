use super::*;

// Foreground waits are bounded; durable Storage work continues afterwards.
pub(super) const STORAGE_WAIT_POLL: Duration = Duration::from_secs(5);
const STORAGE_WAIT_TIMEOUT: Duration = Duration::from_secs(120);

async fn fetch_storage_audio(
    auth: &AuthClient,
    job: &Arc<Job>,
    recording: Uuid,
) -> Result<Option<crate::library::catalog::storage::SharedAudio>, AudioError> {
    crate::library::catalog::storage::fetch_excluding(
        auth,
        recording,
        job.byte_budget,
        Some(&job.scope),
        &[],
        |bytes| job.local_storage_progress(bytes),
    )
    .await
}

pub(super) async fn commit_shared_audio(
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

pub(super) async fn run(
    auth: &AuthClient,
    job: &Arc<Job>,
    recording: Uuid,
    operation_id: Option<&str>,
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
        if let Some(op_id) = operation_id {
            {
                let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
                if profile.device != job.scope.device {
                    return Err(AudioError::AudioProfileUnavailable);
                }
                if profile.storage_request_conflicted(op_id).await? {
                    return Err(AudioError::ExternalAudioUnavailable);
                }
            }
            if let Some(status) =
                crate::library::catalog::storage::download_status(auth, &job.scope, op_id).await?
            {
                job.storage_progress(&status)?;
                match (status.status.as_str(), status.error_code.as_deref()) {
                    ("failed" | "retry", Some("MONOCHROME_AUTH_REQUIRED")) => {
                        return Err(AudioError::MonochromeAuthRequired)
                    }
                    ("failed" | "retry", Some("AUTH_REQUIRED")) => {
                        return Err(AudioError::ExternalProviderAuthenticationRequired)
                    }
                    ("failed", Some("INVALID_MEDIA")) => {
                        return Err(AudioError::DownloadIdentityMismatch)
                    }
                    ("failed", Some("SOURCE_UNAVAILABLE")) => {
                        return Err(AudioError::ExternalSourceMissing)
                    }
                    ("failed", _) => return Err(AudioError::ExternalAudioUnavailable),
                    ("cancelled", _) => return Err(AudioError::DownloadCanceled),
                    _ => {}
                }
            }
        }
    }
    // Storage continues the durable request after this foreground wait.
    Err(AudioError::DownloadStorageWaiting)
}
