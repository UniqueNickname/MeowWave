//! Managed assets never overwrite or remove user-selected local files.
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use sqlx::Connection;

use super::{enqueue, AudioError, FileState, LocalAudioProfile};

const LIMIT: u64 = 40 * 1024 * 1024;

#[derive(sqlx::FromRow, Serialize)]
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
}

pub(super) fn asset_path(
    directory: &std::path::Path,
    id: Uuid,
    extension: &str,
) -> Result<PathBuf, AudioError> {
    if !matches!(extension, "m4a" | "mp3" | "flac" | "wav") {
        return Err(AudioError::AudioFormatUnsupported);
    }
    Ok(directory.join(format!("{id}.{extension}")))
}

pub(crate) fn digest(path: &std::path::Path) -> Result<(i64, Vec<u8>), AudioError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| AudioError::FileMissing)?;
    if !metadata.is_file() || !(1..=LIMIT).contains(&metadata.len()) {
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
        if size > LIMIT {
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
            "SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension
             FROM managed_audio WHERE recording_id = ?",
        )
        .bind(recording.to_string())
        .fetch_optional(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)
    }

    pub(crate) async fn managed_list(&mut self) -> Result<Vec<ManagedAudio>, AudioError> {
        let directory = self.managed_directory()?;
        let assets: Vec<ManagedAudio> = sqlx::query_as(
            "SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension
             FROM managed_audio ORDER BY saved_at DESC, recording_id",
        )
        .fetch_all(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        tauri::async_runtime::spawn_blocking(move || {
            assets
                .into_iter()
                .filter(|asset| {
                    let Some(path) = Uuid::parse_str(&asset.asset_id)
                        .ok()
                        .and_then(|id| asset_path(&directory, id, &asset.extension).ok())
                    else {
                        return false;
                    };
                    fs::symlink_metadata(path).is_ok_and(|metadata| {
                        metadata.is_file()
                            && metadata.file_attributes() & 0x400 == 0
                            && metadata.len() == asset.size_bytes as u64
                    })
                })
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
        let path = asset_path(&self.managed_directory()?, id, &asset.extension)?;
        super::retention::restore_if_needed(&path, id);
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

    pub(crate) async fn commit_managed(
        &mut self,
        recording: Uuid,
        title: String,
        source: &std::path::Path,
        duration_ms: i64,
    ) -> Result<ManagedAudio, AudioError> {
        let previous = self.managed(recording).await?;
        let directory = self.managed_directory()?;
        let asset_id = Uuid::new_v4();
        let extension = source
            .extension()
            .and_then(|value| value.to_str())
            .ok_or(AudioError::AudioFormatUnsupported)?
            .to_owned();
        let destination = asset_path(&directory, asset_id, &extension)?;
        let input_path = source.to_owned();
        let output_path = destination.clone();
        let (size_bytes, sha256) = tauri::async_runtime::spawn_blocking(move || {
            let (size, hash) = digest(&input_path)?;
            fs::create_dir_all(&directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
            let mut part = tempfile::Builder::new()
                .suffix(".part")
                .tempfile_in(&directory)
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
            let mut input = File::open(&input_path).map_err(|_| AudioError::FileMissing)?;
            let copied = std::io::copy(&mut Read::by_ref(&mut input).take(LIMIT + 1), &mut part)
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
            part.persist_noclobber(&output_path)
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
            Ok::<_, AudioError>((size, hash))
        })
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)??;
        let saved_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?
            .as_secs() as i64;
        let asset = ManagedAudio {
            recording_id: recording.to_string(),
            asset_id: asset_id.to_string(),
            title,
            size_bytes,
            sha256,
            duration_ms,
            saved_at,
            extension,
        };
        if let Err(error) = self.write_managed(&asset).await {
            let _ = fs::remove_file(destination);
            return Err(error);
        }
        let previous_path = previous.and_then(|old| {
            let id = Uuid::parse_str(&old.asset_id).ok()?;
            asset_path(&self.managed_directory().ok()?, id, &old.extension).ok()
        });
        if let Some(path) = previous_path {
            let _ = fs::remove_file(path);
        }
        Ok(asset)
    }

    async fn write_managed(&mut self, asset: &ManagedAudio) -> Result<(), AudioError> {
        let mut transaction = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        sqlx::query(
            "INSERT INTO managed_audio (recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(recording_id) DO UPDATE SET asset_id=excluded.asset_id,
             title=excluded.title, size_bytes=excluded.size_bytes, sha256=excluded.sha256,
             duration_ms=excluded.duration_ms, saved_at=excluded.saved_at, extension=excluded.extension",
        )
        .bind(&asset.recording_id)
        .bind(&asset.asset_id)
        .bind(&asset.title)
        .bind(asset.size_bytes)
        .bind(&asset.sha256)
        .bind(asset.duration_ms)
        .bind(asset.saved_at)
        .bind(&asset.extension)
        .execute(&mut *transaction)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        enqueue(
            &mut transaction,
            self.device,
            Uuid::parse_str(&asset.recording_id)
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
            FileState::Available,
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

    #[test]
    fn managed_path_uses_only_supported_extensions() {
        let directory = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        for extension in ["m4a", "mp3", "flac", "wav"] {
            let path = asset_path(directory.path(), id, extension).unwrap();
            assert_eq!(path, directory.path().join(format!("{id}.{extension}")));
        }
        assert!(asset_path(directory.path(), id, "../mp3").is_err());
    }

    #[test]
    fn detects_changed_and_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track.m4a");
        fs::write(&path, b"first").unwrap();
        let first = digest(&path).unwrap();
        fs::write(&path, b"other").unwrap();
        assert_ne!(digest(&path).unwrap(), first);
        fs::write(&path, b"").unwrap();
        assert!(digest(&path).is_err());
    }
}
