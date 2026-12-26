//! Optional, device-local encrypted provider session.
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use super::{valid_id, AuthError, Link, Owner};
use crate::{auth::vault::crypt, library::profile_db::profile_path};

fn path(root: &Path, owner: &Owner) -> Result<PathBuf, AuthError> {
    Ok(profile_path(root, &owner.0, owner.1)?.with_file_name(format!("yandex-{}.dpapi", owner.2)))
}

pub(super) fn load(root: &Path, owner: &Owner) -> Result<Option<Link>, AuthError> {
    let file = match File::open(path(root, owner)?) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(AuthError::CredentialStorageUnavailable),
    };
    let mut encrypted = Vec::new();
    file.take(16 * 1024 + 1)
        .read_to_end(&mut encrypted)
        .map_err(|_| AuthError::SavedSessionUnreadable)?;
    let plaintext = crypt(&mut encrypted, false).map_err(|_| AuthError::SavedSessionUnreadable)?;
    let link: Link =
        serde_json::from_slice(&plaintext).map_err(|_| AuthError::SavedSessionUnreadable)?;
    if !valid_id(&link.uid)
        || link.token.is_empty()
        || link.token.len() > 4096
        || link
            .token
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(AuthError::SavedSessionUnreadable);
    }
    Ok(Some(link))
}

pub(super) fn update(root: &Path, owner: &Owner, link: Option<&Link>) -> Result<(), AuthError> {
    let path = path(root, owner)?;
    let Some(link) = link else {
        return match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(_) => Err(AuthError::CredentialStorageUnavailable),
        };
    };
    let parent = path
        .parent()
        .ok_or(AuthError::CredentialStorageUnavailable)?;
    let mut plaintext = Zeroizing::new(
        serde_json::to_vec(link).map_err(|_| AuthError::CredentialStorageUnavailable)?,
    );
    let encrypted =
        crypt(&mut plaintext, true).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    fs::create_dir_all(parent).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    let mut file =
        NamedTempFile::new_in(parent).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.write_all(&encrypted)
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.as_file()
        .sync_all()
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.persist(path)
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    Ok(())
}
