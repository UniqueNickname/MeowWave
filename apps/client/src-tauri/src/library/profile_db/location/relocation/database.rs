use super::super::{AudioError, ERROR};
use crate::library::local_audio::directory;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use std::{
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    time::Duration,
};

async fn existing(path: &Path) -> Result<SqliteConnection, AudioError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| ERROR)?;
    use std::os::windows::fs::MetadataExt;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 || metadata.len() == 0 {
        return Err(ERROR);
    }
    SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false)
            .busy_timeout(Duration::from_secs(5)),
    )
    .await
    .map_err(|_| ERROR)
}

async fn checked(db: &mut SqliteConnection) -> Result<(), AudioError> {
    let checkpoint: (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&mut *db)
        .await
        .map_err(|_| ERROR)?;
    if checkpoint.0 != 0 {
        return Err(AudioError::DownloadBusy);
    }
    let rows: Vec<String> = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_all(&mut *db)
        .await
        .map_err(|_| ERROR)?;
    if rows.len() != 1 || rows[0] != "ok" {
        return Err(ERROR);
    }
    Ok(())
}

pub(super) fn path_key(path: &Path) -> Result<PathBuf, AudioError> {
    directory::migration::directory_key(path)
}

fn lexical_key(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| {
        lexical_key(path).starts_with(lexical_key(root))
            || path_key(path)
                .ok()
                .zip(path_key(root).ok())
                .is_some_and(|(path, root)| path.starts_with(root))
    })
}

fn decode(bytes: Vec<u8>) -> PathBuf {
    let wide: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    PathBuf::from(std::ffi::OsString::from_wide(&wide))
}

pub(super) async fn source(profile: &Path, target: &Path) -> Result<Option<PathBuf>, AudioError> {
    let mut db = existing(profile).await?;
    checked(&mut db).await?;
    // Resolve the old media setting using the same legacy-layout rule without
    // changing the authoritative database before the pointer commits.
    let row: Option<(String, i64)> =
        sqlx::query_as("SELECT root,layout FROM local_audio_directory WHERE singleton=1")
            .fetch_optional(&mut db)
            .await
            .map_err(|_| ERROR)?;
    let parent = profile.parent().ok_or(ERROR)?;
    let media = if let Some((root, layout)) = row {
        let root = PathBuf::from(root);
        directory::local_root(root.to_str().ok_or(ERROR)?)?;
        let old = directory::managed_path(profile, Some(&root), true)?;
        let new = directory::managed_path(profile, Some(&root), false)?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM managed_audio")
            .fetch_one(&mut db)
            .await
            .map_err(|_| ERROR)?;
        let legacy = layout == 2
            || (layout == 0
                && !(count == 0
                    && directory::empty_directory(&old)
                    && directory::empty_directory(&new)));
        let selected = if legacy { old } else { new };
        if count > 0 && !selected.is_dir() {
            return Err(ERROR);
        }
        if path_key(&selected)? == path_key(&parent.join("managed-audio"))? {
            None
        } else {
            Some(selected)
        }
    } else {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM managed_audio")
            .fetch_one(&mut db)
            .await
            .map_err(|_| ERROR)?;
        if count > 0 && !parent.join("managed-audio").is_dir() {
            return Err(ERROR);
        }
        None
    };
    let mut roots = vec![parent.to_owned(), target.to_owned()];
    roots.extend(media.iter().cloned());
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM local_audio_import_files WHERE pending_file_id IS NOT NULL)",
    )
    .fetch_one(&mut db)
    .await
    .map_err(|_| ERROR)?;
    // Pending file IDs include volume identity. Copying these bytes to another
    // drive would invalidate the import recovery journal, so defer safely.
    if pending {
        return Err(AudioError::DownloadBusy);
    }
    let linked: Vec<Vec<u8>> = sqlx::query_scalar("SELECT windows_path FROM local_audio_links")
        .fetch_all(&mut db)
        .await
        .map_err(|_| ERROR)?;
    let selected: Vec<String> =
        sqlx::query_scalar("SELECT source_path FROM local_file_queue WHERE source_kind='file'")
            .fetch_all(&mut db)
            .await
            .map_err(|_| ERROR)?;
    let importing:Vec<(Vec<u8>,Vec<u8>)>=sqlx::query_as("SELECT source_path,selection_root FROM local_audio_import_files WHERE state NOT IN ('done','canceled')")
        .fetch_all(&mut db).await.map_err(|_|ERROR)?;
    if linked
        .into_iter()
        .any(|bytes| inside(&decode(bytes), &roots))
        || selected
            .into_iter()
            .any(|path| inside(Path::new(&path), &roots))
        || importing
            .into_iter()
            .any(|(path, root)| inside(&decode(path), &roots) || inside(&decode(root), &roots))
    {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    db.close().await.map_err(|_| ERROR)?;
    Ok(media)
}

pub(super) async fn prepare_target(path: &Path) -> Result<(), AudioError> {
    let mut db = existing(path).await?;
    // All active managed paths become profile-relative; the external setting
    // is removed only from the staged database.
    sqlx::query("DELETE FROM local_audio_directory")
        .execute(&mut db)
        .await
        .map_err(|_| ERROR)?;
    checked(&mut db).await?;
    db.close().await.map_err(|_| ERROR)?;
    Ok(())
}
