//! Profile-local music location and verified relocation.
pub(crate) mod migration;
pub(crate) use migration::DirectoryProgress;
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
};

use sqlx::SqliteConnection;

use super::AuthClient;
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

pub(crate) fn local_root(value: &str) -> Result<PathBuf, AudioError> {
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

pub(crate) fn empty_directory(path: &Path) -> bool {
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
) -> Result<crate::downloads::AutoDownloadSettings, AudioError> {
    use crate::library::profile_db::location::relocation;
    let id = relocation::request(auth, root).await?;
    // Reading the policy can initialize SQLite state, so do it BEFORE the
    // checkpoint and copy. No database re-open after prepare.
    let settings = match crate::library::local_audio::auto_download::read(auth).await {
        Ok(settings) => settings,
        Err(error) => {
            if let Some(id) = id {
                relocation::abort_live(&auth.data_root, id, error);
            }
            return Err(error);
        }
    };
    if let Some(id) = id {
        relocation::prepare_live(auth.data_root.clone(), id, progress).await?;
    }
    Ok(settings)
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
