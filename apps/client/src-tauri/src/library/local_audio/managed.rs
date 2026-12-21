//! Managed assets never overwrite or remove user-selected local files.
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use meowwave_native_music::audio_provenance::AudioProvenance;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use sqlx::Connection;

mod download_identity;
pub(crate) mod inventory;
mod placement;
mod recovery;
pub(crate) use recovery::verified_recovery_asset;

use placement::display_name;

use super::{layout, AudioError, FileState, LocalAudioProfile};
use crate::library::{
    availability::{enqueue_report, DownloadObservation, DownloadPlacement, Report},
    catalog::external::SourceInput,
};

pub(crate) struct CommitOrigin {
    pub(crate) source_report: Option<SourceInput>,
    pub(crate) provenance: AudioProvenance,
}

impl CommitOrigin {
    pub(crate) fn new(provenance: AudioProvenance) -> Self {
        Self {
            source_report: None,
            provenance,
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

pub(crate) fn digest(path: &std::path::Path) -> Result<(i64, Vec<u8>), AudioError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| AudioError::FileMissing)?;
    if !metadata.is_file()
        || metadata.file_attributes() & 0x400 != 0
        || metadata.len() == 0
        || i64::try_from(metadata.len()).is_err()
    {
        return Err(AudioError::AudioFormatUnsupported);
    }
    let mut input = File::open(path).map_err(|_| AudioError::FileMissing)?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut size = 0_u64;
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        if size > metadata.len() {
            return Err(AudioError::AudioFormatUnsupported);
        }
        hash.update(&buffer[..read]);
    }
    if size != metadata.len() {
        return Err(AudioError::AudioFormatUnsupported);
    }
    Ok((size as i64, hash.finalize().to_vec()))
}

impl LocalAudioProfile<'_> {
    pub(crate) fn managed_directory(&self) -> Result<PathBuf, AudioError> {
        super::directory::managed_path(&self.path, self.managed_root.as_deref(), self.legacy_layout)
    }

    pub(crate) async fn observed_duration(
        &mut self,
        provider: crate::music::MusicProvider,
        key: &str,
    ) -> Result<Option<u64>, AudioError> {
        let duration: Option<i64> = sqlx::query_scalar(
            "SELECT coalesce(observed_duration_ms, json_extract(payload,'$.duration_ms'))
             FROM provider_observations WHERE device_id=? AND provider=? AND external_key=?",
        )
        .bind(self.device.to_string())
        .bind(provider.as_str())
        .bind(key)
        .fetch_optional(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?
        .flatten();
        Ok(duration
            .and_then(|value| u64::try_from(value).ok())
            .filter(|value| (1..=1_200_000).contains(value)))
    }

    pub(crate) async fn managed(
        &mut self,
        recording: Uuid,
    ) -> Result<Option<ManagedAudio>, AudioError> {
        sqlx::query_as(
            "SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path, provenance, legacy_source_provider, audio_quality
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
        if let Some(asset) = self.verified_managed(recording).await? {
            return Ok(Some(asset));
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
                if let Some(asset) = self.verified_managed(id).await? {
                    return Ok(Some(asset));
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
        let directory = self.managed_directory()?;
        let asset_id = Uuid::new_v4();
        let extension = source
            .extension()
            .and_then(|value| value.to_str())
            .ok_or(AudioError::AudioFormatUnsupported)?
            .to_owned();
        let mut relative = layout::relative_path(metadata, &title, &extension, None);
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
            relative = layout::relative_path(metadata, &title, &extension, Some(asset_id));
        }
        let destination = asset_path(&directory, &extension, &relative)?;
        let input_path = source.to_owned();
        let output_path = destination.clone();
        let measure = acquisition.provenance.measured_audio.is_none();
        let (size_bytes, sha256, part, measured_audio) =
            tauri::async_runtime::spawn_blocking(move || {
                let (size, hash) = digest(&input_path)?;
                let parent = output_path
                    .parent()
                    .ok_or(AudioError::AudioLinkStorageUnavailable)?;
                layout::ensure_directory(parent)?;
                if !super::auto_download::free_bytes(parent).is_some_and(|free| free >= size as u64)
                {
                    return Err(AudioError::AudioLinkStorageUnavailable);
                }
                let mut part = tempfile::Builder::new()
                    .suffix(".part")
                    .tempfile_in(parent)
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
                    meowwave_native_music::audio_quality::measure(part.as_file_mut())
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
        let provenance = if let Some(old) = same_file.filter(|old| old.provenance.is_some()) {
            old.provenance.clone()
        } else {
            Some(
                serde_json::to_string(&acquisition.provenance)
                    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
            )
        };
        let audio_quality = measured_audio
            .or(acquisition.provenance.measured_audio)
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
        };
        part.persist_noclobber(&destination)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        if let Err(error) = self
            .write_managed(&asset, acquisition.source_report, metadata)
            .await
        {
            let _ = fs::remove_file(destination);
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
        Ok(asset)
    }

    async fn write_managed(
        &mut self,
        asset: &ManagedAudio,
        observation: Option<SourceInput>,
        metadata: &layout::Metadata,
    ) -> Result<(), AudioError> {
        let mut transaction = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        sqlx::query(
            "INSERT INTO managed_audio (recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path, catalog_payload, provenance, audio_quality)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(recording_id) DO UPDATE SET asset_id=excluded.asset_id,
             title=excluded.title, size_bytes=excluded.size_bytes, sha256=excluded.sha256,
             duration_ms=excluded.duration_ms, saved_at=excluded.saved_at, extension=excluded.extension,
             relative_path=excluded.relative_path, catalog_payload=excluded.catalog_payload,
             provenance=CASE WHEN managed_audio.sha256=excluded.sha256
                THEN coalesce(managed_audio.provenance,excluded.provenance) ELSE excluded.provenance END,
             audio_quality=excluded.audio_quality,
             legacy_source_provider=CASE WHEN managed_audio.sha256=excluded.sha256 THEN managed_audio.legacy_source_provider END",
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
        .execute(&mut *transaction)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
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
mod tests;
