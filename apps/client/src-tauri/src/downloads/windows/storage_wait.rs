use super::*;

// Foreground waits are bounded; durable Storage work continues afterwards.
pub(super) const STORAGE_WAIT_POLL: Duration = Duration::from_secs(5);
const STORAGE_WAIT_TIMEOUT: Duration = Duration::from_secs(120);

async fn fetch_storage_audio(
    auth: &AuthClient,
    job: &Arc<Job>,
    recording: Uuid,
    operation_id: Option<&str>,
) -> Result<Option<crate::library::catalog::storage::SharedAudio>, AudioError> {
    crate::library::catalog::storage::fetch_download(
        auth,
        recording,
        job.byte_budget,
        &job.scope,
        operation_id,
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
    let digest = crate::library::catalog::storage::digest_bytes(&shared.digest)
        .ok_or(AudioError::DownloadIdentityMismatch)?;
    let size = std::fs::metadata(&shared.audio.path)
        .map_err(|_| AudioError::FileMissing)?
        .len();
    let size = i64::try_from(size).map_err(|_| AudioError::DownloadIdentityMismatch)?;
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
                expected_bytes: Some((size, digest)),
                ..crate::library::local_audio::managed::CommitOrigin::new(shared.provenance)
            },
        )
        .await?;
    crate::library::catalog::storage::recovery::retire(
        &shared.scope,
        shared.audio.directory.path(),
    );
    Ok(())
}

// Status follows a recording across requests. The first poll can still see the previous job.
fn confirmed_cancellation(
    previous: &mut Option<AudioError>,
    code: Option<&str>,
) -> Option<AudioError> {
    let error = match code {
        Some("OWNER_CANCELLED") => AudioError::DownloadOwnerCanceled,
        Some("SOURCE_PREFERENCE_SUPERSEDED") => AudioError::DownloadSourceSuperseded,
        Some("DOWNLOAD_INTENT_INACTIVE" | "UNCONFIRMED_DOWNLOAD_INTENT") => {
            AudioError::DownloadIntentInactive
        }
        _ => AudioError::DownloadStorageCanceled,
    };
    (previous.replace(error) == Some(error)).then_some(error)
}

pub(super) async fn run(
    auth: &AuthClient,
    job: &Arc<Job>,
    recording: Uuid,
    operation_id: Option<&str>,
) -> Result<(), AudioError> {
    job.attempt(Phase::Resolving, Some(DownloadAttempt::Storage))?;
    if let Some(shared) = fetch_storage_audio(auth, job, recording, operation_id).await? {
        return commit_shared_audio(auth, job, shared).await;
    }
    job.attempt(Phase::Waiting, Some(DownloadAttempt::Storage))?;
    let deadline = tokio::time::Instant::now() + STORAGE_WAIT_TIMEOUT;
    let mut previous_cancellation = None;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(STORAGE_WAIT_POLL).await;
        if lock(&job.state)?.phase == Phase::Canceled {
            return Err(AudioError::DownloadCanceled);
        }
        if let Some(shared) = fetch_storage_audio(auth, job, recording, operation_id).await? {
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
            let status =
                crate::library::catalog::storage::download_status(auth, &job.scope, op_id).await?;
            if let Some(status) = status {
                job.storage_progress(&status)?;
                if status.status == "cancelled" {
                    if let Some(error) = confirmed_cancellation(
                        &mut previous_cancellation,
                        status.error_code.as_deref(),
                    ) {
                        return Err(error);
                    }
                    continue;
                }
                previous_cancellation = None;
                match (status.status.as_str(), status.error_code.as_deref()) {
                    ("retry", Some("WAITING_FOR_SOURCE")) => {
                        return Err(AudioError::DownloadWaitingForSource)
                    }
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
                    _ => {}
                }
            } else {
                previous_cancellation = None;
            }
        }
    }
    // Storage continues the durable request after this foreground wait.
    Err(AudioError::DownloadStorageWaiting)
}

#[test]
fn cancellation_requires_two_matching_reports() {
    let mut previous = None;
    assert_eq!(
        confirmed_cancellation(&mut previous, Some("OWNER_CANCELLED")),
        None
    );
    assert_eq!(
        confirmed_cancellation(&mut previous, Some("SOURCE_PREFERENCE_SUPERSEDED")),
        None
    );
    assert_eq!(
        confirmed_cancellation(&mut previous, Some("SOURCE_PREFERENCE_SUPERSEDED")),
        Some(AudioError::DownloadSourceSuperseded)
    );
}
