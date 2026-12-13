//! Managed assets never overwrite or remove user-selected local files.
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use sqlx::Connection;

use super::{layout, AudioError, FileState, LocalAudioProfile};
use crate::auth::{
    availability::{enqueue_report, DownloadObservation, DownloadPlacement, Report},
    catalog::external::SourceInput,
};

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
    #[serde(skip)]
    pub(crate) relative_path: String,
}

pub(super) fn asset_path(
    directory: &Path,
    extension: &str,
    relative_path: &str,
) -> Result<PathBuf, AudioError> {
    if !matches!(extension, "m4a" | "mp3" | "flac" | "wav") {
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
            "SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path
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
            "SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path
             FROM managed_audio ORDER BY saved_at DESC, recording_id",
        )
        .fetch_all(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        tauri::async_runtime::spawn_blocking(move || {
            assets
                .into_iter()
                .filter(|asset| {
                    let Ok(path) = asset_path(&directory, &asset.extension, &asset.relative_path)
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

    pub(crate) async fn download_display(&mut self, recording: &str) -> DownloadDisplay {
        use crate::auth::catalog::display_metadata;
        let hint = display_metadata::read(&mut self.database, self.device, recording)
            .await
            .ok()
            .flatten();
        let current = crate::auth::catalog::projection::read_display(
            &mut self.database,
            self.device,
            recording,
        )
        .await
        .unwrap_or_default();
        let value = |key: &str| current["metadata"][key].as_str().map(str::to_owned);
        let placement = display_metadata::cached_placement(&mut self.database, recording)
            .await
            .ok()
            .flatten();
        let title = current["title"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| hint.as_ref().map(|value| value.title.clone()));
        let names = current["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|artist| artist["name"].as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let artist = (!names.is_empty())
            .then_some(names)
            .or_else(|| value("artist_label"))
            .or_else(|| hint.as_ref().map(|value| value.artist.clone()));
        let album = value("album_title")
            .or_else(|| placement.as_ref().map(|(_, title)| title.clone()))
            .or_else(|| hint.as_ref().and_then(|value| value.album.clone()));
        let discovery_track_id = value("discovery_id")
            .or_else(|| hint.as_ref().and_then(|value| value.discovery_id.clone()));
        let discovery_artist_id = current["artists"][0]["discovery_id"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| value("discovery_artist_id"))
            .or_else(|| hint.as_ref().and_then(|value| value.artist_id.clone()));
        let discovery_album_id = value("discovery_album_id");
        let artist_artwork_url = current["artists"][0]["artwork"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                hint.as_ref()
                    .and_then(|value| value.artist_artwork_url.clone())
            });
        let artwork_key = value("artwork_url")
            .or_else(|| value("release_id"))
            .or_else(|| placement.map(|(id, _)| id))
            .or_else(|| hint.and_then(|value| value.artwork_url));
        let recovery_query = if artist.is_none()
            || album.is_none()
            || artwork_key.is_none()
            || discovery_artist_id.is_none()
            || discovery_album_id.is_none()
        {
            display_metadata::recovery_query(&mut self.database, self.device, recording)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let identity_keys =
            display_metadata::identity_keys(&mut self.database, self.device, recording)
                .await
                .unwrap_or_default();
        DownloadDisplay {
            identity_keys,
            discovery_track_id,
            discovery_artist_id,
            discovery_album_id,
            title,
            artist,
            version_kind: current["version_kind"].as_str().map(str::to_owned),
            album,
            artwork_key,
            artist_artwork_url,
            recovery_query,
        }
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

    pub(crate) async fn commit_managed(
        &mut self,
        recording: Uuid,
        title: String,
        source: &std::path::Path,
        duration_ms: i64,
        metadata: &layout::Metadata,
        observation: Option<SourceInput>,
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
        let (size_bytes, sha256) = tauri::async_runtime::spawn_blocking(move || {
            let (size, hash) = digest(&input_path)?;
            let parent = output_path
                .parent()
                .ok_or(AudioError::AudioLinkStorageUnavailable)?;
            layout::ensure_directory(parent)?;
            if !super::auto_download::free_bytes(parent).is_some_and(|free| free >= size as u64) {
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
            relative_path: relative,
        };
        if let Err(error) = self.write_managed(&asset, observation, metadata).await {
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
            "INSERT INTO managed_audio (recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(recording_id) DO UPDATE SET asset_id=excluded.asset_id,
             title=excluded.title, size_bytes=excluded.size_bytes, sha256=excluded.sha256,
             duration_ms=excluded.duration_ms, saved_at=excluded.saved_at, extension=excluded.extension,
             relative_path=excluded.relative_path",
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
                        artwork_url: metadata.artwork_url.clone(),
                        artist_artwork_url: metadata.artist_artwork_url.clone(),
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

fn display_name(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && !value.chars().any(char::is_control))
        .then(|| value.chars().take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_path_uses_only_supported_extensions() {
        let directory = tempfile::tempdir().unwrap();
        for extension in ["m4a", "mp3", "flac", "wav"] {
            let relative = format!("Artist/Album/Track.{extension}");
            let path = asset_path(directory.path(), extension, &relative).unwrap();
            assert_eq!(
                path,
                directory
                    .path()
                    .join("Artist")
                    .join("Album")
                    .join(format!("Track.{extension}"))
            );
        }
        assert!(asset_path(directory.path(), "../mp3", "Artist/Album/Track.mp3").is_err());
        assert!(asset_path(directory.path(), "mp3", "flat.mp3").is_err());
    }

    #[test]
    fn hashes_audio_larger_than_the_old_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track.flac");
        let size = 41 * 1024 * 1024;
        File::create(&path).unwrap().set_len(size).unwrap();
        assert_eq!(digest(&path).unwrap().0, size as i64);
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
