//! Count only explicitly linked local files, without reading audio bytes or
//! walking the user's folders. Paths never leave the native profile.
use std::{
    collections::HashSet,
    ffi::OsString,
    fs,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
};

use sqlx::SqliteConnection;

use super::{directory, layout, AudioError};

pub(crate) struct LinkedInventory {
    managed: HashSet<String>,
    links: Vec<Vec<u8>>,
}

fn path_key(path: &Path) -> String {
    let raw = path.as_os_str().to_string_lossy().replace('/', "\\");
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_lowercase()
}

impl LinkedInventory {
    pub(crate) async fn read(
        db: &mut SqliteConnection,
        profile: &Path,
    ) -> Result<Self, AudioError> {
        let error = |_| AudioError::AudioLinkStorageUnavailable;
        let links: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT DISTINCT windows_path FROM local_audio_links")
                .fetch_all(&mut *db)
                .await
                .map_err(error)?;
        if links.is_empty() {
            return Ok(Self {
                managed: HashSet::new(),
                links,
            });
        }
        let (root, legacy) = directory::read_root(db, profile).await?;
        let root = directory::managed_path(profile, root.as_deref(), legacy)?;
        let managed: Vec<(String, String)> =
            sqlx::query_as("SELECT relative_path, extension FROM managed_audio")
                .fetch_all(db)
                .await
                .map_err(error)?;
        let managed = managed
            .into_iter()
            .filter_map(|(relative, ext)| layout::resolve(&root, &relative, &ext).ok())
            .map(|path| path_key(&path))
            .collect();
        Ok(Self { managed, links })
    }

    pub(crate) fn totals(mut self) -> (i64, i64) {
        let mut files: i64 = 0;
        let mut bytes: i64 = 0;
        for raw in self.links {
            let (wide, rest) = raw.as_chunks::<2>();
            if !rest.is_empty() {
                continue;
            }
            let parts: Vec<u16> = wide.iter().map(|p| u16::from_le_bytes(*p)).collect();
            let path = PathBuf::from(OsString::from_wide(&parts));
            if !matches!(path.components().next(),
                Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
                || !path.is_absolute()
                || !self.managed.insert(path_key(&path))
            {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(path) else {
                continue;
            };
            if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() == 0 {
                continue;
            }
            files = files.saturating_add(1);
            bytes = bytes.saturating_add(i64::try_from(meta.len()).unwrap_or(i64::MAX));
        }
        (files, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[test]
    fn counts_present_linked_bytes_once_without_counting_managed_paths_again() {
        let dir = tempfile::tempdir().unwrap();
        let linked = dir.path().join("linked.mp3");
        let managed = dir.path().join("managed.mp3");
        fs::write(&linked, b"linked").unwrap();
        fs::write(&managed, b"managed").unwrap();
        let bytes = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        let inventory = LinkedInventory {
            managed: HashSet::from([path_key(&managed)]),
            links: vec![
                bytes(&linked),
                bytes(&linked),
                bytes(&managed),
                bytes(&dir.path().join("missing.mp3")),
                bytes(dir.path()),
            ],
        };
        assert_eq!(inventory.totals(), (1, 6));
    }
}
