//! Managed assets never overwrite or remove user-selected local files.
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use meowwave_native_music::audio_provenance::AudioProvenance;
use serde::Serialize;
use uuid::Uuid;

mod digest;
mod download_identity;
mod reuse;
pub(crate) use digest::digest;
mod import_recovery;
pub(crate) mod inventory;
mod placement;
mod quality;
mod recovery;
mod write;
pub(crate) use recovery::verified_recovery_asset;
pub(crate) mod reconcile;

use super::{layout, AudioError, LocalAudioProfile};
use crate::library::{availability::FileState, catalog::external::SourceInput};

#[derive(Clone)]
pub(crate) struct QualityUpgrade {
    pub(crate) recording: Uuid,
    pub(crate) asset_id: String,
    pub(crate) quality: meowwave_native_music::audio_provenance::MeasuredAudio,
}

pub(crate) fn measure_quality(
    path: &Path,
) -> Option<meowwave_native_music::audio_provenance::MeasuredAudio> {
    quality::measure(path)
}

pub(crate) struct CommitOrigin {
    pub(crate) source_report: Option<SourceInput>,
    pub(crate) provenance: AudioProvenance,
    pub(crate) local_import: Option<LocalImportOrigin>,
    pub(crate) upgrade: Option<QualityUpgrade>,
    pub(crate) expected_bytes: Option<(i64, Vec<u8>)>,
}

pub(crate) struct LocalImportOrigin {
    pub(crate) job_id: String,
    pub(crate) file_key: String,
    pub(crate) attempt: i64,
    pub(crate) offer_to_storage: bool,
    pub(crate) declared_origin: Option<String>,
    pub(crate) size: i64,
    pub(crate) digest: Vec<u8>,
}

impl CommitOrigin {
    pub(crate) fn new(provenance: AudioProvenance) -> Self {
        Self {
            source_report: None,
            provenance,
            local_import: None,
            upgrade: None,
            expected_bytes: None,
        }
    }
}

impl Default for CommitOrigin {
    fn default() -> Self {
        Self::new(AudioProvenance::unknown())
    }
}

pub(crate) struct DownloadDisplay {
    pub(crate) title: Option<String>,
    pub(crate) artist: Option<String>,
    pub(crate) version_kind: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) artwork_key: Option<String>,
    pub(crate) artist_artwork_url: Option<String>,
    pub(crate) recovery_query: Option<String>,
    pub(crate) identity_keys: Vec<String>,
    pub(crate) discovery_track_id: Option<String>,
    pub(crate) discovery_artist_id: Option<String>,
    pub(crate) discovery_album_id: Option<String>,
}

#[derive(sqlx::FromRow, Serialize, PartialEq)]
pub(crate) struct ManagedAudio {
    pub(crate) recording_id: String,
    pub(crate) asset_id: String,
    pub(crate) title: String,
    pub(crate) size_bytes: i64,
    #[serde(skip)]
    pub(crate) sha256: Vec<u8>,
    pub(crate) duration_ms: i64,
    pub(crate) saved_at: i64,
    #[serde(skip)]
    pub(crate) extension: String,
    #[serde(skip)]
    pub(crate) relative_path: String,
    #[serde(skip)]
    pub(crate) provenance: Option<String>,
    #[serde(skip)]
    pub(crate) legacy_source_provider: Option<String>,
    #[serde(skip)]
    pub(crate) audio_quality: Option<String>,
    #[serde(skip)]
    pub(crate) declared_import_origin: Option<String>,
}

impl ManagedAudio {
    pub(crate) fn origin_header(&self) -> Option<String> {
        serde_json::from_str::<AudioProvenance>(self.provenance.as_deref()?)
            .ok()?
            .origin?
            .header_value()
    }
}

pub(super) fn asset_path(
    directory: &Path,
    extension: &str,
    relative_path: &str,
) -> Result<PathBuf, AudioError> {
    if !matches!(
        extension,
        "m4a" | "mp3" | "flac" | "wav" | "aac" | "ogg" | "opus"
    ) {
        return Err(AudioError::AudioFormatUnsupported);
    }
    let path = layout::resolve(directory, relative_path, extension)?;
    layout::check_parents(
        path.parent()
            .ok_or(AudioError::AudioLinkStorageUnavailable)?,
    )?;
    Ok(path)
}

impl LocalAudioProfile<'_> {
    pub(crate) fn managed_directory(&self) -> Result<PathBuf, AudioError> {
        super::directory::managed_path(&self.path, self.managed_root.as_deref(), self.legacy_layout)
    }

    pub(crate) async fn managed(
        &mut self,
        recording: Uuid,
    ) -> Result<Option<ManagedAudio>, AudioError> {
        sqlx::query_as(
            "SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path, provenance, legacy_source_provider, audio_quality, declared_import_origin
             FROM managed_audio WHERE recording_id = ?",
        )
        .bind(recording.to_string())
        .fetch_optional(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)
    }

    #[cfg(test)]
    pub(crate) async fn managed_list(&mut self) -> Result<Vec<ManagedAudio>, AudioError> {
        let directory = self.managed_directory()?;
        let assets = inventory::assets(&mut self.database, -1).await?;
        tauri::async_runtime::spawn_blocking(move || {
            assets
                .into_iter()
                .filter(|asset| inventory::present(&directory, asset))
                .collect()
        })
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)
    }

    pub(crate) async fn verified_managed(
        &mut self,
        recording: Uuid,
    ) -> Result<Option<(ManagedAudio, PathBuf)>, AudioError> {
        let Some(asset) = self.managed(recording).await? else {
            return Ok(None);
        };
        let id = Uuid::parse_str(&asset.asset_id)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        let directory = self.managed_directory()?;
        let path = asset_path(&directory, &asset.extension, &asset.relative_path)?;
        super::retention::restore_if_needed(&directory, &path, id);
        let check_path = path.clone();
        let checked = tauri::async_runtime::spawn_blocking(move || digest(&check_path))
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        if checked.is_ok_and(|(size, hash)| size == asset.size_bytes && hash == asset.sha256) {
            return Ok(Some((asset, path)));
        }
        // A manually linked file may still be available.
        if self.linked(recording).await?.is_none() {
            self.observe(recording, false).await?;
        }
        Ok(None)
    }

    pub(crate) async fn verified_managed_for_playback(
        &mut self,
        recording: Uuid,
    ) -> Result<Option<(ManagedAudio, PathBuf)>, AudioError> {
        if let Some((mut asset, path)) = self.verified_managed(recording).await? {
            quality::repair(self, &mut asset, &path).await;
            return Ok(Some((asset, path)));
        }
        let aliases: Vec<String> = sqlx::query_scalar(
            "WITH RECURSIVE linked(id) AS (
               SELECT ?1
               UNION SELECT json_extract(r.payload,'$.recording_id') FROM cached_entities r
               JOIN linked l ON r.entity_id=l.id WHERE r.kind='recording_redirect'
               UNION SELECT r.entity_id FROM cached_entities r JOIN linked l
               ON json_extract(r.payload,'$.recording_id')=l.id WHERE r.kind='recording_redirect'
             )
             SELECT a.recording_id FROM managed_audio a JOIN linked l ON l.id=a.recording_id
             WHERE a.recording_id<>?1 ORDER BY a.saved_at DESC",
        )
        .bind(recording.to_string())
        .fetch_all(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        for alias in aliases {
            if let Ok(id) = Uuid::parse_str(&alias) {
                if let Some((mut asset, path)) = self.verified_managed(id).await? {
                    quality::repair(self, &mut asset, &path).await;
                    return Ok(Some((asset, path)));
                }
            }
        }
        Ok(None)
    }

    pub(crate) async fn commit_managed(
        &mut self,
        recording: Uuid,
        title: String,
        source: &std::path::Path,
        duration_ms: i64,
        metadata: &layout::Metadata,
        mut acquisition: CommitOrigin,
    ) -> Result<ManagedAudio, AudioError> {
        let previous = self.managed(recording).await?;
        if let (Some(import), Some(previous)) = (&acquisition.local_import, &previous) {
            if previous.sha256 != import.digest || previous.size_bytes != import.size {
                return Err(AudioError::DownloadIdentityMismatch);
            }
            return self
                .verified_managed(recording)
                .await?
                .map(|(existing, _)| existing)
                .ok_or(AudioError::DownloadIdentityMismatch);
        }
        let directory = self.managed_directory()?;
        let asset_id = Uuid::new_v4();
        let extension = source
            .extension()
            .and_then(|value| value.to_str())
            .ok_or(AudioError::AudioFormatUnsupported)?
            .to_owned();
        let mut relative = layout::relative_path(&directory, metadata, &title, &extension, None);
        let candidate = asset_path(&directory, &extension, &relative)?;
        let registered: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM managed_audio WHERE relative_path=? COLLATE NOCASE AND recording_id<>?)",
        )
        .bind(&relative)
        .bind(recording.to_string())
        .fetch_one(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        if registered || layout::occupied(&candidate)? {
            relative =
                layout::relative_path(&directory, metadata, &title, &extension, Some(asset_id));
        }
        let destination = asset_path(&directory, &extension, &relative)?;
        let input_path = source.to_owned();
        let output_path = destination.clone();
        let measure =
            acquisition.upgrade.is_some() || acquisition.provenance.measured_audio.is_none();
        let bulk = acquisition.local_import.is_some();
        let expected = acquisition
            .local_import
            .as_ref()
            .map(|origin| (origin.size, origin.digest.clone()))
            .or_else(|| acquisition.expected_bytes.take());
        let owner = match &expected {
            Some((size, hash)) if !bulk => self.matching_audio(*size, hash).await,
            _ => None,
        };
        let (size_bytes, sha256, part, measured_audio) =
            tauri::async_runtime::spawn_blocking(move || {
                let (size, hash) = digest(&input_path)?;
                if expected
                    .as_ref()
                    .is_some_and(|(bytes, expected_hash)| *bytes != size || *expected_hash != hash)
                {
                    return Err(AudioError::DownloadIdentityMismatch);
                }
                let parent = output_path
                    .parent()
                    .ok_or(AudioError::AudioLinkStorageUnavailable)?;
                layout::ensure_directory(parent)?;
                if let Some(owner) = owner {
                    if let Some(part) = reuse::linked_part(&owner, parent, size, &hash) {
                        let measured = if measure {
                            quality::measure(part.path())
                        } else {
                            None
                        };
                        return Ok((size, hash, part, measured));
                    }
                }
                if !super::auto_download::free_bytes(parent).is_some_and(|free| free >= size as u64)
                {
                    return Err(AudioError::AudioLinkStorageUnavailable);
                }
                // Bulk imports already have a journaled, private staging
                // directory on this same volume. Include the managed-copy
                // part in its recovery instead of leaving an untracked part.
                let (part_dir, prefix) = if bulk {
                    (
                        input_path
                            .parent()
                            .ok_or(AudioError::AudioLinkStorageUnavailable)?,
                        ".bulk-commit-",
                    )
                } else {
                    (parent, ".")
                };
                let mut part = tempfile::Builder::new()
                    .prefix(prefix)
                    .suffix(".part")
                    .tempfile_in(part_dir)
                    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
                let mut input = File::open(&input_path).map_err(|_| AudioError::FileMissing)?;
                let copied = std::io::copy(
                    &mut Read::by_ref(&mut input).take(size as u64 + 1),
                    &mut part,
                )
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
                if copied != size as u64 {
                    return Err(AudioError::AudioFormatUnsupported);
                }
                part.flush()
                    .and_then(|_| part.as_file().sync_all())
                    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
                if digest(part.path())? != (size, hash.clone()) {
                    return Err(AudioError::AudioFormatUnsupported);
                }
                let measured = if measure {
                    quality::measure(part.path())
                } else {
                    None
                };
                Ok::<_, AudioError>((size, hash, part, measured))
            })
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)??;
        let saved_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?
            .as_secs() as i64;
        if let Some(origin) = acquisition.provenance.origin.as_mut() {
            if acquisition.provenance.downloaded_via
                != meowwave_native_music::audio_provenance::Delivery::Storage
            {
                origin.observed_at_ms.get_or_insert(saved_at * 1000);
            }
        }
        let same_file = previous.as_ref().filter(|old| old.sha256 == sha256);
        let provenance = Some(
            write::preserve_provenance(
                same_file.and_then(|old| old.provenance.as_deref()),
                &acquisition.provenance,
            )
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
        );
        let audio_quality = if acquisition.upgrade.is_some() {
            measured_audio
        } else {
            measured_audio.or(acquisition.provenance.measured_audio)
        }
        .map(|audio| serde_json::to_string(&audio))
        .transpose()
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?
        .or_else(|| same_file.and_then(|old| old.audio_quality.clone()));
        let asset = ManagedAudio {
            recording_id: recording.to_string(),
            asset_id: asset_id.to_string(),
            title,
            size_bytes,
            sha256,
            duration_ms,
            saved_at,
            extension,
            relative_path: relative,
            provenance,
            legacy_source_provider: same_file.and_then(|old| old.legacy_source_provider.clone()),
            audio_quality,
            declared_import_origin: same_file
                .and_then(|old| old.declared_import_origin.clone())
                .or_else(|| {
                    acquisition
                        .local_import
                        .as_ref()
                        .and_then(|origin| origin.declared_origin.clone())
                })
                .or_else(|| {
                    if !acquisition.provenance.local_file {
                        return None;
                    }
                    acquisition
                        .provenance
                        .declared_import_origin
                        .as_deref()
                        .and_then(meowwave_native_music::audio_provenance::validate_declared_origin)
                        .map(str::to_owned)
                }),
        };
        if let Some(upgrade) = &acquisition.upgrade {
            if previous
                .as_ref()
                .is_none_or(|old| old.asset_id != upgrade.asset_id)
                || asset
                    .audio_quality
                    .as_deref()
                    .and_then(|raw| serde_json::from_str(raw).ok())
                    .is_none_or(|new| {
                        !meowwave_native_music::audio_quality::strictly_better(
                            &upgrade.quality,
                            &new,
                        )
                    })
            {
                return Err(AudioError::DownloadNoBetterQuality);
            }
        }
        if let Some(import) = &acquisition.local_import {
            self.journal_import_placement(&asset, import, part.as_file())
                .await?;
        }
        part.persist_noclobber(&destination)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        if let Err(error) = self
            .write_managed(
                &asset,
                acquisition.source_report,
                metadata,
                acquisition.local_import.as_ref(),
                acquisition.upgrade.as_ref(),
            )
            .await
        {
            if acquisition.local_import.is_none() {
                let _ = fs::remove_file(destination);
            }
            // The import journal can prove file ownership on the next pass.
            return Err(error);
        }
        // A replaced row may refer to a damaged or user-modified file.
        // Fail closed on any manual links; cleanup must not fail the new commit.
        let previous_path = previous.and_then(|old| {
            let path = asset_path(&directory, &old.extension, &old.relative_path).ok()?;
            if path == destination {
                return None;
            }
            let (size, hash) = digest(&path).ok()?;
            (size == old.size_bytes && hash == old.sha256).then_some(path)
        });
        if let Some(path) = previous_path {
            let linked: Result<bool, _> =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM local_audio_links)")
                    .fetch_one(&mut self.database)
                    .await;
            if matches!(linked, Ok(false)) {
                let _ = fs::remove_file(path);
            }
        }
        if layout::write_cover(&destination, metadata.cover.as_deref()).is_err() {
            eprintln!("meowwave: could not save optional album artwork");
        }
        self.managed_committed();
        crate::background_artwork::download_intents::notify();
        if acquisition.upgrade.is_some()
            || acquisition
                .local_import
                .as_ref()
                .is_some_and(|origin| origin.offer_to_storage)
        {
            self.wake.notice(crate::profile_work::wake::Lane::Reports);
        }
        Ok(asset)
    }
}

#[cfg(test)]
mod tests;
