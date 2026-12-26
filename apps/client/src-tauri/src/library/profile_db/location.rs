//! Installation-local pointers; the moved SQLite database cannot locate itself.
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use uuid::Uuid;

use crate::library::local_audio::{directory, layout};
use crate::{audio::AudioError, auth::AuthError};

pub(crate) mod relocation;

const REGISTRY: &str = "profile-locations";
const MARKER: &str = ".meowwave-profile-location.json";
const LIMIT: u64 = 64 * 1024;
const ERROR: AudioError = AudioError::AudioLinkStorageUnavailable;

static EXISTING: std::sync::LazyLock<
    std::sync::Mutex<std::collections::BTreeMap<PathBuf, Location>>,
> = std::sync::LazyLock::new(Default::default);

/// Runtime opens of relocated profiles must never create a new database if
/// the drive disappears between path resolution and connection setup.
pub(crate) fn requires_existing(path: &Path) -> Result<bool, AuthError> {
    let locations = EXISTING
        .lock()
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let Some(location) = locations.get(path).cloned() else {
        return Ok(false);
    };
    drop(locations);
    validate_marked(
        path.parent().ok_or(AuthError::SyncStorageUnavailable)?,
        &location,
    )
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(true)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Location {
    version: u8,
    pub(crate) profile: Uuid,
    pub(crate) base: Option<PathBuf>,
    pub(crate) movement: Uuid,
}

impl Location {
    pub(crate) fn new(profile: Uuid, base: Option<PathBuf>, movement: Uuid) -> Self {
        Self {
            version: 1,
            profile,
            base,
            movement,
        }
    }
}

fn registry(root: &Path) -> PathBuf {
    root.join(REGISTRY)
}

pub(crate) fn pointer_path(root: &Path, id: Uuid) -> PathBuf {
    registry(root).join(format!("{id}.json"))
}

pub(crate) fn journal_path(root: &Path, id: Uuid) -> PathBuf {
    registry(root).join(format!("{id}.move.json"))
}

pub(crate) fn directory_path(root: &Path, id: Uuid, base: Option<&Path>) -> PathBuf {
    let profiles = base.map_or_else(|| root.join("profiles"), |base| base.join("profiles"));
    profiles.join(id.to_string())
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, AudioError> {
    layout::check_parents(path.parent().ok_or(ERROR)?)?;
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ERROR),
    };
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 || metadata.len() > LIMIT {
        return Err(ERROR);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| ERROR)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ERROR)?;
    if bytes.len() as u64 > LIMIT {
        return Err(ERROR);
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|_| ERROR)
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), AudioError> {
    let parent = path.parent().ok_or(ERROR)?;
    layout::ensure_directory(parent)?;
    layout::check_parents(parent)?;
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file() || m.file_attributes() & 0x400 != 0) {
        return Err(ERROR);
    }
    let bytes = serde_json::to_vec(value).map_err(|_| ERROR)?;
    if bytes.len() as u64 > LIMIT {
        return Err(ERROR);
    }
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| ERROR)?;
    file.write_all(&bytes).map_err(|_| ERROR)?;
    file.as_file().sync_all().map_err(|_| ERROR)?;
    file.persist(path).map_err(|_| ERROR)?;
    Ok(())
}

pub(crate) fn read_location(root: &Path, id: Uuid) -> Result<Option<Location>, AudioError> {
    let location: Option<Location> = read_json(&pointer_path(root, id))?;
    if let Some(value) = &location {
        if value.version != 1 || value.profile != id {
            return Err(ERROR);
        }
    }
    Ok(location)
}

pub(crate) fn validate_marked(directory: &Path, location: &Location) -> Result<(), AudioError> {
    layout::check_parents(directory)?;
    let marker: Option<Location> = read_json(&directory.join(MARKER))?;
    if marker.as_ref() != Some(location) {
        return Err(ERROR);
    }
    let metadata = fs::symlink_metadata(directory.join("sync.sqlite")).map_err(|_| ERROR)?;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 || metadata.len() == 0 {
        return Err(ERROR);
    }
    Ok(())
}

pub(crate) fn write_marker(directory: &Path, location: &Location) -> Result<(), AudioError> {
    write_json(&directory.join(MARKER), location)
}

pub(crate) fn resolve(root: &Path, id: Uuid) -> Result<PathBuf, AuthError> {
    let location = read_location(root, id).map_err(|_| AuthError::SyncStorageUnavailable)?;
    if relocation::requires_recovery(root, id, location.as_ref())
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Err(AuthError::SyncStorageUnavailable);
    }
    let directory = directory_path(
        root,
        id,
        location.as_ref().and_then(|value| value.base.as_deref()),
    );
    if let Some(location) = &location {
        if let Some(base) = &location.base {
            directory::local_root(base.to_str().ok_or(AuthError::SyncStorageUnavailable)?)
                .map_err(|_| AuthError::SyncStorageUnavailable)?;
        }
        // Never create a new empty database in place of a missing moved profile.
        validate_marked(&directory, location).map_err(|_| AuthError::SyncStorageUnavailable)?;
    }
    let path = directory.join("sync.sqlite");
    if let Some(location) = location {
        EXISTING
            .lock()
            .map_err(|_| AuthError::SyncStorageUnavailable)?
            .insert(path.clone(), location);
    }
    Ok(path)
}

pub(crate) fn profile_directories(root: &Path) -> Vec<PathBuf> {
    let mut ids = std::collections::BTreeSet::new();
    if let Ok(entries) = fs::read_dir(root.join("profiles")) {
        for entry in entries.flatten() {
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| Uuid::parse_str(name).ok())
            {
                ids.insert(id);
            }
        }
    }
    if let Ok(entries) = fs::read_dir(registry(root)) {
        for entry in entries.flatten() {
            if let Some(id) = entry
                .path()
                .file_stem()
                .and_then(|name| name.to_str())
                .and_then(|name| Uuid::parse_str(name).ok())
            {
                ids.insert(id);
            }
        }
    }
    ids.into_iter()
        .filter_map(|id| {
            resolve(root, id)
                .ok()
                .and_then(|path| path.parent().map(Path::to_owned))
        })
        .collect()
}

#[cfg(test)]
mod tests;
