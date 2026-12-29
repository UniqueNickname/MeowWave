//! Walk saved tracks only while the normal download queue is idle.
use super::*;
use crate::library::{catalog::storage, local_audio::managed::QualityUpgrade};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Scan {
    scope: Option<ProfileScope>,
    after: String,
    next: Option<Instant>,
}

impl DownloadService {
    pub(super) async fn refresh_flac(&self, auth: &AuthClient) -> Result<bool, AudioError> {
        let scope = scope(auth).await?;
        let after = {
            let mut scan = lock(&self.flac_scan)?;
            if scan.scope.as_ref() != Some(&scope) {
                *scan = Scan {
                    scope: Some(scope.clone()),
                    ..Default::default()
                };
            }
            if scan.next.is_some_and(|next| Instant::now() < next) {
                return Ok(false);
            }
            scan.after.clone()
        };
        let candidate = {
            let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
            if profile.device != scope.device {
                return Err(AudioError::AudioProfileUnavailable);
            }
            profile.next_non_flac(&after).await?
        };
        let Some((id, asset_id)) = candidate else {
            let mut scan = lock(&self.flac_scan)?;
            scan.after.clear();
            scan.next = Some(Instant::now() + Duration::from_secs(300));
            return Ok(false);
        };
        let recording = Uuid::parse_str(&id).map_err(|_| AudioError::DownloadIdentityMismatch)?;
        lock(&self.flac_scan)?.after = id;
        let Some(digest) = storage::imported_flac(auth, &scope, recording).await? else {
            return Ok(true);
        };
        let _lease = self
            .maintenance
            .try_lock()
            .map_err(|_| AudioError::DownloadBusy)?;
        let budget = {
            let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
            if profile.device != scope.device || profile.has_pending_file().await? {
                return Err(AudioError::DownloadBusy);
            }
            let Some((old, _)) = profile.verified_managed(recording).await? else {
                return Ok(true);
            };
            if old.asset_id != asset_id
                || storage::digest_bytes(&digest).as_ref() == Some(&old.sha256)
            {
                return Ok(true);
            }
            profile.replacement_capacity(recording).await?
        };
        if budget == 0 {
            return Ok(true);
        }
        let upgrade = QualityUpgrade::imported_flac(recording, asset_id);
        let job = local_file::begin_job(self, scope, recording, budget, false, Some(upgrade))?;
        let result = async {
            job.attempt(Phase::Downloading, Some(DownloadAttempt::Storage))?;
            let shared =
                storage::fetch_excluding(auth, recording, budget, Some(&job.scope), &[], |bytes| {
                    job.transfer_progress(bytes)
                })
                .await?
                .filter(|shared| shared.digest == digest)
                .ok_or(AudioError::DownloadStorageWaiting)?;
            commit_shared_audio(auth, &job, shared).await
        }
        .await;
        job.finish(&result);
        result.map(|_| true)
    }
}
