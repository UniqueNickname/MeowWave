use super::*;

impl LocalAudioProfile<'_> {
    #[cfg(windows)]
    pub(crate) async fn request_storage_download(
        &mut self,
        recording: Uuid,
        manual: Option<(&str, bool)>,
    ) -> Result<String, AudioError> {
        let id = match manual {
            Some((id, ignore)) => {
                crate::library::storage_audio_sync::manual_youtube(
                    &mut self.database,
                    self.device,
                    recording,
                    id,
                    ignore,
                )
                .await
            }
            None => {
                crate::library::storage_audio_sync::explicit(
                    &mut self.database,
                    self.device,
                    recording,
                )
                .await
            }
        }
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        self.wake.notice(crate::profile_work::wake::Lane::Reports);
        Ok(id)
    }

    /// Offer verified managed bytes as an exact upload.
    #[cfg(windows)]
    pub(crate) async fn offer_storage_baseline(
        &mut self,
        recording: Uuid,
        digest: &[u8],
    ) -> Result<String, AudioError> {
        let op_id = crate::library::storage_audio_sync::offer_quality_upgrade(
            &mut self.database,
            self.device,
            recording,
            digest,
        )
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        self.wake.notice(crate::profile_work::wake::Lane::Reports);
        Ok(op_id)
    }

    #[cfg(windows)]
    pub(crate) async fn request_storage_improvement(
        &mut self,
        recording: Uuid,
    ) -> Result<String, AudioError> {
        let op_id = crate::library::storage_audio_sync::improve_quality(
            &mut self.database,
            self.device,
            recording,
        )
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        self.wake.notice(crate::profile_work::wake::Lane::Reports);
        Ok(op_id)
    }

    #[cfg(windows)]
    pub(crate) async fn storage_request_conflicted(
        &mut self,
        op_id: &str,
    ) -> Result<bool, AudioError> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE kind='storage_audio'
             AND op_id=? AND state='conflict')",
        )
        .bind(op_id)
        .fetch_one(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)
    }
}
