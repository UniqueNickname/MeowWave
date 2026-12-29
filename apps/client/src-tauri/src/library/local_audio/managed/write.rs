//! Persist the exact managed asset and its availability in one transaction.
use super::placement::display_name;
use super::*;
use crate::library::availability::{
    enqueue_report, DownloadObservation, DownloadPlacement, Report,
};
use sqlx::Connection;

const ERROR: AudioError = AudioError::AudioLinkStorageUnavailable;

/// Only the caller's identical-digest row is eligible for enrichment.
pub(super) fn preserve_provenance(
    previous: Option<&str>,
    incoming: &AudioProvenance,
) -> Result<String, serde_json::Error> {
    use meowwave_native_music::audio_provenance::Delivery;
    let Some(raw) = previous else {
        return serde_json::to_string(incoming);
    };
    if !incoming.local_file || incoming.origin.is_some() {
        return Ok(raw.to_owned());
    }
    let Ok(old) = serde_json::from_str::<AudioProvenance>(raw) else {
        return Ok(raw.to_owned());
    };
    if old.downloaded_via != Delivery::Storage || old.origin.is_some() {
        return Ok(raw.to_owned());
    }
    let declared = old
        .declared_import_origin
        .clone()
        .or_else(|| incoming.declared_import_origin.clone());
    serde_json::to_string(&old.with_local_file(true, declared.as_deref()))
}

impl LocalAudioProfile<'_> {
    pub(crate) async fn offer_existing_import(
        &mut self,
        asset: &ManagedAudio,
    ) -> Result<(), AudioError> {
        let mut tx = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| ERROR)?;
        let recording = Uuid::parse_str(&asset.recording_id).map_err(|_| ERROR)?;
        crate::library::storage_audio_sync::offer_bulk_import(
            &mut tx,
            self.device,
            recording,
            &asset.sha256,
            asset.extension.eq_ignore_ascii_case("flac"),
        )
        .await
        .map_err(|_| ERROR)?;
        tx.commit().await.map_err(|_| ERROR)?;
        self.wake.notice(crate::profile_work::wake::Lane::Reports);
        Ok(())
    }

    pub(super) async fn write_managed(
        &mut self,
        asset: &ManagedAudio,
        observation: Option<SourceInput>,
        metadata: &layout::Metadata,
        local_import: Option<&LocalImportOrigin>,
        upgrade: Option<&QualityUpgrade>,
        replace_shared: bool,
    ) -> Result<(), AudioError> {
        let mut transaction = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        if let Some(upgrade) = upgrade {
            let unchanged: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM managed_audio WHERE recording_id=? AND asset_id=?)",
            )
            .bind(&asset.recording_id)
            .bind(&upgrade.asset_id)
            .fetch_one(&mut *transaction)
            .await
            .map_err(|_| ERROR)?;
            if !unchanged {
                return Err(AudioError::DownloadCanceled);
            }
        }
        let saved = sqlx::query(
            "INSERT INTO managed_audio (recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path, catalog_payload, provenance, audio_quality, declared_import_origin)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(recording_id) DO UPDATE SET asset_id=excluded.asset_id,
             title=excluded.title, size_bytes=excluded.size_bytes, sha256=excluded.sha256,
             duration_ms=excluded.duration_ms, saved_at=excluded.saved_at, extension=excluded.extension,
             relative_path=excluded.relative_path, catalog_payload=excluded.catalog_payload,
             provenance=CASE WHEN managed_audio.sha256=excluded.sha256
                THEN coalesce(managed_audio.provenance,excluded.provenance) ELSE excluded.provenance END,
             audio_quality=excluded.audio_quality,
             legacy_source_provider=CASE WHEN managed_audio.sha256=excluded.sha256 THEN managed_audio.legacy_source_provider END,
             declared_import_origin=CASE WHEN managed_audio.sha256=excluded.sha256
                THEN coalesce(managed_audio.declared_import_origin, excluded.declared_import_origin) ELSE excluded.declared_import_origin END
             WHERE NOT ?",
        )
        .bind(&asset.recording_id)
        .bind(&asset.asset_id)
        .bind(&asset.title)
        .bind(asset.size_bytes)
        .bind(&asset.sha256)
        .bind(asset.duration_ms)
        .bind(asset.saved_at)
        .bind(&asset.extension)
        .bind(&asset.relative_path)
        .bind(&metadata.catalog_payload)
        .bind(&asset.provenance)
        .bind(&asset.audio_quality)
        .bind(asset.declared_import_origin.as_deref())
        .bind((local_import.is_some() || replace_shared) && upgrade.is_none())
        .execute(&mut *transaction)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        if saved.rows_affected() != 1 {
            return Err(AudioError::DownloadIdentityMismatch);
        }
        if let Some(origin) = local_import {
            let updated = sqlx::query(
                "UPDATE local_audio_import_files SET state='done',asset_id=?,bytes_committed=size_bytes,error=NULL,
                     pending_path=NULL,pending_extension=NULL,pending_file_id=NULL
                 WHERE job_id=? AND file_key=? AND attempts=? AND state='committing'
                 AND recording_id=? AND sha256=? AND size_bytes=?",
            )
            .bind(&asset.asset_id).bind(&origin.job_id).bind(&origin.file_key).bind(origin.attempt)
            .bind(&asset.recording_id).bind(&asset.sha256).bind(asset.size_bytes)
            .execute(&mut *transaction).await.map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
            if updated.rows_affected() != 1 {
                return Err(AudioError::DownloadCanceled);
            }
            if origin.offer_to_storage {
                crate::library::storage_audio_sync::offer_bulk_import(
                    &mut transaction,
                    self.device,
                    Uuid::parse_str(&asset.recording_id).map_err(|_| ERROR)?,
                    &asset.sha256,
                    asset.extension.eq_ignore_ascii_case("flac"),
                )
                .await
                .map_err(|_| ERROR)?;
            }
        }
        let from_storage = asset
            .provenance
            .as_deref()
            .and_then(|raw| serde_json::from_str::<AudioProvenance>(raw).ok())
            .is_some_and(|origin| {
                origin.downloaded_via == meowwave_native_music::audio_provenance::Delivery::Storage
            });
        if (upgrade.is_some() || replace_shared) && local_import.is_none() && !from_storage {
            crate::library::storage_audio_sync::offer_quality_upgrade(
                &mut transaction,
                self.device,
                Uuid::parse_str(&asset.recording_id).map_err(|_| ERROR)?,
                &asset.sha256,
            )
            .await
            .map_err(|_| ERROR)?;
        }
        super::reconcile::retire_satisfied(&mut transaction, self.device, &asset.recording_id)
            .await
            .map_err(|_| ERROR)?;
        // The intent is committed with the new managed audio but the cover
        // is read and sent to Storage only by the background worker.
        crate::background_artwork::download_intents::enqueue(
            &mut transaction,
            &asset.recording_id,
            &asset.asset_id,
        )
        .await
        .map_err(|_| ERROR)?;
        enqueue_report(
            &mut transaction,
            self.device,
            Uuid::parse_str(&asset.recording_id)
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
            Report {
                state: FileState::Available,
                download: observation.map(|source| DownloadObservation {
                    provider: source.provider,
                    external_key: source.external_key,
                    duration_ms: asset.duration_ms,
                    placement: Some(DownloadPlacement {
                        artist: display_name(&metadata.artist),
                        album: display_name(&metadata.album),
                        release_date: metadata.year.map(|year| format!("{year:04}")),
                        disc: metadata.disc.filter(|n| (1..=99999).contains(n)),
                        track: metadata.track.filter(|n| (1..=99999).contains(n)),
                        artwork_url: metadata
                            .artwork_url
                            .as_deref()
                            .filter(|raw| meowwave_native_music::download_artwork::admissible(raw))
                            .map(str::to_owned),
                        artist_artwork_url: metadata
                            .artist_artwork_url
                            .as_deref()
                            .filter(|raw| meowwave_native_music::download_artwork::admissible(raw))
                            .map(str::to_owned),
                    }),
                }),
            },
        )
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        transaction
            .commit()
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::{
        audio_provenance::{AudioOrigin, Delivery, Method},
        MusicProvider,
    };

    #[test]
    fn identical_storage_bytes_fill_old_local_metadata_without_replacing_provenance() {
        let legacy = serde_json::to_string(&AudioProvenance::new(Delivery::Storage, None)).unwrap();
        let incoming =
            AudioProvenance::new(Delivery::Storage, None).with_local_file(true, Some("Nyaa.si"));
        let json = preserve_provenance(Some(&legacy), &incoming).unwrap();
        let result: AudioProvenance = serde_json::from_str(&json).unwrap();
        assert!(result.local_file);
        assert_eq!(result.declared_import_origin.as_deref(), Some("Nyaa.si"));
        let other =
            AudioProvenance::new(Delivery::Storage, None).with_local_file(true, Some("Other"));
        assert_eq!(preserve_provenance(Some(&json), &other).unwrap(), json);
        let verified = AudioOrigin::descriptor(
            MusicProvider::Youtube,
            "ABCDEFGHIJK",
            Method::ProviderDownload,
            None,
        );
        let json =
            serde_json::to_string(&AudioProvenance::new(Delivery::Storage, verified)).unwrap();
        assert_eq!(preserve_provenance(Some(&json), &incoming).unwrap(), json);
    }
}
