use super::*;

impl LocalAudioProfile<'_> {
    pub(crate) async fn verified_managed_for_download(
        &mut self,
        recording: Uuid,
        discovery_id: Option<&str>,
    ) -> Result<Option<(ManagedAudio, PathBuf)>, AudioError> {
        if let Some(asset) = self.verified_managed_for_playback(recording).await? {
            return Ok(Some(asset));
        }
        // The automatic and catalog actions do not carry the displayed
        // discovery ID. Reuse an exact observation only when unambiguous
        // (two observed IDs are allowed if they are a verified pair).
        let resolved = if discovery_id.is_none() {
            exact_discovery_for_recording(&mut self.database, self.device, recording).await?
        } else {
            None
        };
        let Some(discovery_id) = discovery_id
            .or(resolved.as_deref())
            .filter(|id| meowwave_native_music::discovery_id::Entity::Track.valid(id))
        else {
            return Ok(None);
        };
        // Different audio sources have different catalog UUIDs, even when
        // both were explicitly resolved for the exact same metadata track.
        // Only accept a verified local file tied to that exact track ID.
        let aliases =
            aliases_for_download(&mut self.database, self.device, recording, discovery_id).await?;
        for alias in aliases {
            if let Ok(id) = Uuid::parse_str(&alias) {
                if let Some(asset) = self.verified_managed(id).await? {
                    return Ok(Some(asset));
                }
            }
        }
        Ok(None)
    }
}

async fn exact_discovery_for_recording(
    db: &mut sqlx::SqliteConnection,
    device: Uuid,
    recording: Uuid,
) -> Result<Option<String>, AudioError> {
    sqlx::query_scalar(
        "WITH known(id) AS (
             SELECT json_extract(payload,'$.metadata.discovery_id') FROM cached_entities
             WHERE kind='recording' AND entity_id=?1
             UNION SELECT json_extract(display_metadata,'$.discovery_id') FROM provider_observations
             WHERE device_id=?2 AND recording_id=?1
         ), usable(id) AS (SELECT id FROM known WHERE id IS NOT NULL)
         SELECT min(id) FROM usable HAVING count(*)=1 OR (count(*)=2 AND EXISTS (
             SELECT 1 FROM verified_discovery_recording_aliases
             WHERE discovery_id IN (SELECT id FROM usable) AND alias_id IN (SELECT id FROM usable)
         ))",
    )
    .bind(recording.to_string())
    .bind(device.to_string())
    .fetch_optional(db)
    .await
    .map_err(|_| AudioError::AudioLinkStorageUnavailable)
}

async fn aliases_for_download(
    db: &mut sqlx::SqliteConnection,
    device: Uuid,
    recording: Uuid,
    discovery_id: &str,
) -> Result<Vec<String>, AudioError> {
    sqlx::query_scalar(
        "WITH track_ids(id) AS (
             SELECT ?2 UNION SELECT alias_id FROM verified_discovery_recording_aliases
                        WHERE discovery_id=?2
         )
         SELECT DISTINCT a.recording_id FROM managed_audio a
             WHERE a.recording_id<>?1 AND (
                 json_extract(a.catalog_payload,'$.metadata.discovery_id') IN (SELECT id FROM track_ids)
                 OR EXISTS (SELECT 1 FROM cached_entities c
                     WHERE c.kind='recording' AND c.entity_id=a.recording_id
                       AND json_extract(c.payload,'$.metadata.discovery_id') IN (SELECT id FROM track_ids))
                 OR EXISTS (SELECT 1 FROM provider_observations o
                     WHERE o.device_id=?3 AND o.recording_id=a.recording_id
                       AND json_extract(o.display_metadata,'$.discovery_id') IN (SELECT id FROM track_ids))
             ) ORDER BY a.saved_at DESC",
    )
    .bind(recording.to_string())
    .bind(discovery_id)
    .bind(device.to_string())
    .fetch_all(db)
    .await
    .map_err(|_| AudioError::AudioLinkStorageUnavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn album_request_finds_playlist_audio_from_synced_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::library::profile_db::open_database(&dir.path().join("profile.sqlite"))
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let playlist = Uuid::new_v4().to_string();
        let album = Uuid::new_v4();
        sqlx::query("INSERT INTO cached_entities VALUES ('recording',?,1,?)")
            .bind(&playlist)
            .bind(
                serde_json::json!({"metadata":{"discovery_id":"mc-t-166869518053498880"}})
                    .to_string(),
            )
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO managed_audio(recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,relative_path)
                     VALUES (?,'asset','Warmaster',1,zeroblob(32),129399,1,'track.m4a')")
            .bind(&playlist).execute(&mut db).await.unwrap();
        let owners = aliases_for_download(&mut db, device, album, "mc-t-166869518053498880")
            .await
            .unwrap();
        assert_eq!(owners, vec![playlist]);
        assert!(aliases_for_download(&mut db, device, album, "2766318621")
            .await
            .unwrap()
            .is_empty());
    }
}
