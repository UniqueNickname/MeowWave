use super::*;

impl LocalAudioProfile<'_> {
    pub(crate) async fn inventory_revision(&mut self) -> Result<String, AudioError> {
        let ids: Vec<String> = sqlx::query_scalar("SELECT asset_id FROM managed_audio ORDER BY recording_id")
            .fetch_all(&mut self.database)
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        let mut hash = Sha256::new();
        for id in ids {
            hash.update(id.as_bytes());
        }
        Ok(format!("{:x}", hash.finalize()))
    }
}
