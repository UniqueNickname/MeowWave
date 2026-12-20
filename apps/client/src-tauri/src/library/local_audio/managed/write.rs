//! Persist the exact managed asset and its availability in one transaction.
use super::placement::display_name;
use super::*;
use crate::library::availability::{
    enqueue_report, DownloadObservation, DownloadPlacement, Report,
};
use sqlx::Connection;

impl LocalAudioProfile<'_> {
    pub(super) async fn write_managed(
        &mut self,
        asset: &ManagedAudio,
        observation: Option<SourceInput>,
        metadata: &layout::Metadata,
        local_import: Option<&LocalImportOrigin>,
    ) -> Result<(), AudioError> {
        let mut transaction = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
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
        .bind(local_import.is_some())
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
        }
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
