//! Resolve lyric sidecars through the verified, profile-owned download registry.
use std::{
    fs,
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{directory, managed::asset_path};

pub(crate) const MAX_SIDECAR: usize = 2 * 1024 * 1024;

pub(crate) async fn audio_path(
    db: &mut SqliteConnection,
    profile: &Path,
    recording: Uuid,
) -> Option<PathBuf> {
    let (root, legacy) = directory::read_root(db, profile).await.ok()?;
    let root = directory::managed_path(profile, root.as_deref(), legacy).ok()?;
    let (extension, relative, size): (String, String, i64) = sqlx::query_as(
        "SELECT extension,relative_path,size_bytes FROM managed_audio WHERE recording_id=?",
    )
    .bind(recording.to_string())
    .fetch_optional(db)
    .await
    .ok()??;
    let audio = asset_path(&root, &extension, &relative).ok()?;
    let metadata = fs::symlink_metadata(&audio).ok()?;
    (metadata.is_file()
        && metadata.file_attributes() & 0x400 == 0
        && i64::try_from(metadata.len()).ok() == Some(size))
    .then_some(audio)
}

pub(crate) fn path(audio: &Path, recording: Uuid, extension: &str) -> PathBuf {
    audio.with_extension(format!("meowwave-{recording}.{extension}"))
}

pub(crate) fn read(path: &Path) -> Option<Vec<u8>> {
    super::layout::check_parents(path.parent()?).ok()?;
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file()
        || metadata.file_attributes() & 0x400 != 0
        || metadata.len() > MAX_SIDECAR as u64
    {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_SIDECAR as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_SIDECAR).then_some(bytes)
}

/// Replace only a previously validated, unchanged managed file. Never follow
/// reparse points or overwrite a separately supplied user text.
pub(crate) fn write(path: &Path, bytes: &[u8], previous: Option<&[u8]>) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_SIDECAR {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if super::layout::check_parents(parent).is_err() {
        return false;
    }
    let existing = read(path);
    if existing.as_deref() == Some(bytes) {
        return true;
    }
    if existing.is_some() && existing.as_deref() != previous {
        return false;
    }
    let Ok(mut part) = tempfile::Builder::new().suffix(".part").tempfile_in(parent) else {
        return false;
    };
    if part
        .write_all(bytes)
        .and_then(|_| part.as_file().sync_all())
        .is_err()
    {
        return false;
    }
    if existing.is_some() {
        if read(path) != existing {
            return false;
        }
        part.persist(path).is_ok()
    } else {
        part.persist_noclobber(path).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_never_overwrites_an_unrecognized_file() {
        let directory = tempfile::tempdir().unwrap();
        let audio = directory.path().join("song.m4a");
        let text = path(&audio, Uuid::new_v4(), "lrc");
        fs::write(&text, b"manual").unwrap();
        assert!(!write(&text, b"downloaded", None));
        assert_eq!(read(&text).as_deref(), Some(b"manual".as_slice()));
        assert!(write(&text, b"downloaded", Some(b"manual")));
        assert_eq!(read(&text).as_deref(), Some(b"downloaded".as_slice()));
    }
}
