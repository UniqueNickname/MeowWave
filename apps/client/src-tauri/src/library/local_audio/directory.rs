//! Profile-local music location and verified relocation.
mod migration;
pub(crate) use migration::DirectoryProgress;
use std::{
    fs,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
};

use sqlx::SqliteConnection;

use super::{AuthClient, LocalAudioProfile};
use crate::audio::AudioError;

const ERROR: AudioError = AudioError::AudioLinkStorageUnavailable;

pub(crate) async fn read_root(
    db: &mut SqliteConnection,
    profile: &Path,
) -> Result<(Option<PathBuf>, bool), AudioError> {
    let row: Option<(String, i64)> =
        sqlx::query_as("SELECT root, layout FROM local_audio_directory WHERE singleton=1")
            .fetch_optional(&mut *db)
            .await
            .map_err(|_| ERROR)?;
    let Some((root, mut layout)) = row else {
        return Ok((None, false));
    };
    let root = PathBuf::from(root);
    if layout == 0 {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM managed_audio")
            .fetch_one(&mut *db)
            .await
            .map_err(|_| ERROR)?;
        let old = managed_path(profile, Some(&root), true)?;
        let new = managed_path(profile, Some(&root), false)?;
        layout = if count == 0 && empty_directory(&old) && empty_directory(&new) {
            1
        } else {
            2
        };
        sqlx::query("UPDATE local_audio_directory SET layout=? WHERE singleton=1")
            .bind(layout)
            .execute(db)
            .await
            .map_err(|_| ERROR)?;
    }
    Ok((Some(root), layout == 2))
}

pub(crate) fn managed_path(
    profile: &Path,
    root: Option<&Path>,
    legacy: bool,
) -> Result<PathBuf, AudioError> {
    let parent = profile.parent().ok_or(ERROR)?;
    match root {
        Some(root) => {
            let key = parent
                .file_name()
                .and_then(|part| part.to_str())
                .ok_or(ERROR)?;
            uuid::Uuid::parse_str(key).map_err(|_| ERROR)?;
            if legacy {
                Ok(root.join("MeowWave").join(key).join("managed-audio"))
            } else {
                Ok(root.join(key))
            }
        }
        None => Ok(parent.join("managed-audio")),
    }
}

fn local_root(value: &str) -> Result<PathBuf, AudioError> {
    let path = PathBuf::from(value);
    if value.is_empty()
        || value.len() > 1024
        || !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        || path.components().any(|component| match component {
            Component::ParentDir => true,
            Component::Normal(part) => part.to_str().is_none_or(|part| {
                part.ends_with(['.', ' '])
                    || part.contains(':')
                    || part.chars().any(char::is_control)
            }),
            _ => false,
        })
    {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    // A selected base directory must exist and must not traverse a junction,
    // symlink, network share, or other reparse point.
    if !path
        .ancestors()
        .filter(|part| !part.as_os_str().is_empty())
        .all(|part| {
            fs::symlink_metadata(part)
                .is_ok_and(|metadata| metadata.is_dir() && metadata.file_attributes() & 0x400 == 0)
        })
    {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    Ok(path)
}

fn empty_directory(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            metadata.is_dir()
                && metadata.file_attributes() & 0x400 == 0
                && fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
        }
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

pub(crate) async fn change(
    auth: &AuthClient,
    root: Option<String>,
    progress: tauri::ipc::Channel<DirectoryProgress>,
) -> Result<bool, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let root = root.as_deref().map(local_root).transpose()?;
    if root == profile.managed_root {
        return Ok(false);
    }
    let source = profile.managed_directory()?;
    let target = managed_path(&profile.path, root.as_deref(), false)?;
    super::layout::check_parents(&source)?;
    super::layout::check_parents(&target)?;
    let parent = target.parent().ok_or(ERROR)?;
    super::layout::ensure_directory(parent)?;
    let source_key = migration::directory_key(&source)?;
    let target_key = migration::directory_key(&target)?;
    if source_key == target_key {
        return Ok(false);
    }
    if source_key.starts_with(&target_key) || target_key.starts_with(&source_key) {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM managed_audio")
        .fetch_one(&mut profile.database)
        .await
        .map_err(|_| ERROR)?;
    if count > 0 && !source.is_dir() {
        return Err(ERROR);
    }
    // A manually linked file is not owned by the download directory migration.
    let links: Vec<Vec<u8>> = sqlx::query_scalar("SELECT windows_path FROM local_audio_links")
        .fetch_all(&mut profile.database)
        .await
        .map_err(|_| ERROR)?;
    for bytes in links {
        let wide: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let path = PathBuf::from(std::ffi::OsString::from_wide(&wide));
        if migration::directory_key(&path)
            .is_ok_and(|key| key.starts_with(&source_key) || key.starts_with(&target_key))
        {
            return Err(AudioError::DownloadDirectoryInvalid);
        }
    }

    // The session lock and download/audio maintenance leases remain held.
    // Copy and verify off the async executor; never delete the old tree before
    // the database has committed the new root.
    let prepared =
        tauri::async_runtime::spawn_blocking(move || migration::prepare(source, target, progress))
            .await
            .map_err(|_| ERROR)??;

    if let Some(root) = root {
        let root = root.to_str().ok_or(AudioError::DownloadDirectoryInvalid)?;
        sqlx::query("INSERT INTO local_audio_directory (singleton,root,layout) VALUES (1,?,1) ON CONFLICT(singleton) DO UPDATE SET root=excluded.root,layout=1")
            .bind(root)
            .execute(&mut profile.database)
            .await
            .map_err(|_| ERROR)?;
    } else {
        sqlx::query("DELETE FROM local_audio_directory WHERE singleton=1")
            .execute(&mut profile.database)
            .await
            .map_err(|_| ERROR)?;
    }

    // If cleanup fails, the new verified directory is already authoritative.
    // Report the leftover copy instead of pretending the move fully completed.
    Ok(
        tauri::async_runtime::spawn_blocking(move || prepared.cleanup())
            .await
            .unwrap_or(true),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_root_uses_distinct_profile_directories_and_rejects_nonempty_targets() {
        let dir = tempfile::tempdir().unwrap();
        let first = uuid::Uuid::new_v4().to_string();
        let second = uuid::Uuid::new_v4().to_string();
        let profile = dir.path().join(&first).join("sync.sqlite");
        let other = dir.path().join(second).join("sync.sqlite");
        let target = managed_path(&profile, Some(dir.path()), false).unwrap();
        assert_ne!(
            target,
            managed_path(&other, Some(dir.path()), false).unwrap()
        );
        assert_eq!(target, dir.path().join(first));
        assert!(empty_directory(&target));
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("asset.mp3"), b"fixture").unwrap();
        assert!(!empty_directory(&target));
        assert!(local_root("relative").is_err());
        assert!(local_root(r"\\server\share").is_err());
    }
}
