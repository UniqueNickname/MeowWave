use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const EXTENSIONS: [&str; 7] = ["m4a", "mp3", "flac", "wav", "aac", "ogg", "opus"];

pub(super) struct Staging {
    root: PathBuf,
    token: Uuid,
}

fn path(root: &Path, token: Uuid) -> PathBuf {
    root.join(format!(".bulk-import-{token}"))
}

impl Staging {
    pub(super) fn create(root: PathBuf, token: Uuid) -> io::Result<Self> {
        fs::create_dir(path(&root, token))?;
        Ok(Self { root, token })
    }

    pub(super) fn audio_path(&self, source: &Path) -> Option<PathBuf> {
        let extension = source.extension()?.to_str()?.to_ascii_lowercase();
        let extension = match extension.as_str() {
            "mp4" => "m4a",
            "oga" => "ogg",
            ext if EXTENSIONS.contains(&ext) => ext,
            _ => return None,
        };
        Some(path(&self.root, self.token).join(format!("audio.{extension}")))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = cleanup(&self.root, self.token);
    }
}

/// Only the exact native journal token and expected fixed staging filenames
/// are eligible. Never recurse, follow a junction, or delete unknown entries.
pub(super) fn cleanup(root: &Path, token: Uuid) -> io::Result<()> {
    crate::library::local_audio::layout::check_parents(root)
        .map_err(|_| io::ErrorKind::PermissionDenied)?;
    let directory = path(root, token);
    let metadata = match fs::symlink_metadata(&directory) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let verified = fs::read_dir(&directory)?
        .map(|entry| {
            let entry = entry?;
            let name = entry.file_name();
            let entry_path = entry.path();
            let metadata = fs::symlink_metadata(&entry_path)?;
            let own_file = name.to_str().is_some_and(|name| {
                EXTENSIONS.iter().any(|ext| name == format!("audio.{ext}"))
                    || name
                        .strip_prefix(".bulk-commit-")
                        .and_then(|name| name.strip_suffix(".part"))
                        .is_some_and(|id| {
                            id.len() == 6 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
                        })
            });
            if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 || !own_file {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(entry_path)
        })
        .collect::<io::Result<Vec<_>>>()?;
    if verified.len() > 2 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    for file in verified {
        fs::remove_file(file)?;
    }
    fs::remove_dir(directory)
}
