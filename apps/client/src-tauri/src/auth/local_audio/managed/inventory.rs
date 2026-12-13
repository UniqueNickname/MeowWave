use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

use super::*;

impl LocalAudioProfile<'_> {
    pub(crate) async fn inventory_revision(&mut self) -> Result<String, AudioError> {
        let ids: Vec<(String, String)> = sqlx::query_as(
            "SELECT recording_id, asset_id FROM managed_audio ORDER BY recording_id",
        )
        .fetch_all(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        let mut hash = Sha256::new();
        for (recording, asset) in ids {
            hash.update(recording.as_bytes());
            hash.update([0]);
            hash.update(asset.as_bytes());
            hash.update([0]);
        }
        Ok(URL_SAFE_NO_PAD.encode(hash.finalize()))
    }
}
