//! Local profile-scoped Crawlora credential, never returned to the webview.
use tauri::State;

use super::AuthClient;
use crate::audio::AudioError;

#[tauri::command]
pub(crate) async fn crawlora_key(
    auth: State<'_, AuthClient>,
    key: Option<String>,
) -> Result<Option<bool>, AudioError> {
    #[cfg(windows)]
    {
        windows::configure(&auth, key).await.map(Some)
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, key);
        Ok(None)
    }
}

#[cfg(windows)]
pub(crate) use windows::load_key;

#[cfg(windows)]
mod windows {
    use std::{
        fs::{self, File},
        io::{ErrorKind, Read, Write},
        path::{Path, PathBuf},
    };

    use zeroize::Zeroizing;

    use super::*;
    use crate::auth::{
        catalog::external::{hold_profile_scope, profile_scope, ProfileScope},
        vault,
    };

    fn storage_error<T>(_: T) -> AudioError {
        AudioError::AudioLinkStorageUnavailable
    }

    fn key_path(scope: &ProfileScope) -> PathBuf {
        scope
            .path
            .with_file_name(format!("crawlora-{}.dpapi", scope.device))
    }

    fn valid(key: &[u8]) -> bool {
        !key.is_empty() && key.len() <= 4096 && key.iter().all(|byte| (33..=126).contains(byte))
    }

    fn read(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, AudioError> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(storage_error(error)),
        };
        let mut encrypted = Vec::new();
        file.take(16 * 1024 + 1)
            .read_to_end(&mut encrypted)
            .map_err(storage_error)?;
        let key = vault::crypt(&mut encrypted, false).map_err(storage_error)?;
        if !valid(&key) {
            return Err(AudioError::CrawloraKeyRequired);
        }
        Ok(Some(key))
    }

    fn write(path: &Path, key: &mut [u8]) -> Result<(), AudioError> {
        if !valid(key) {
            return Err(AudioError::CrawloraAuthFailed);
        }
        let encrypted = vault::crypt(key, true).map_err(storage_error)?;
        let root = path.parent().ok_or(AudioError::AudioLinkStorageUnavailable)?;
        fs::create_dir_all(root).map_err(storage_error)?;
        let mut file = tempfile::NamedTempFile::new_in(root).map_err(storage_error)?;
        file.write_all(&encrypted).map_err(storage_error)?;
        file.as_file().sync_all().map_err(storage_error)?;
        file.persist(path).map_err(storage_error)?;
        Ok(())
    }

    pub(super) async fn configure(auth: &AuthClient, key: Option<String>) -> Result<bool, AudioError> {
        let key = key.map(|value| Zeroizing::new(value.into_bytes()));
        let scope = profile_scope(auth)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        let _lease = hold_profile_scope(auth, &scope)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        let path = key_path(&scope);
        match key {
            None => Ok(read(&path)?.is_some()),
            Some(key) if key.is_empty() => match fs::remove_file(path) {
                Ok(()) => Ok(false),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
                Err(error) => Err(storage_error(error)),
            },
            Some(mut key) => {
                write(&path, &mut key)?;
                Ok(true)
            }
        }
    }

    pub(crate) async fn load_key(
        auth: &AuthClient,
        scope: &ProfileScope,
    ) -> Result<Zeroizing<Vec<u8>>, AudioError> {
        let _lease = hold_profile_scope(auth, scope)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        read(&key_path(scope))?.ok_or(AudioError::CrawloraKeyRequired)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn protected_key_round_trip_and_replacement() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("crawlora.dpapi");
            assert!(read(&path).unwrap().is_none());
            let mut first = b"synthetic-key".to_vec();
            write(&path, &mut first).unwrap();
            assert_ne!(fs::read(&path).unwrap().as_slice(), b"synthetic-key");
            assert_eq!(read(&path).unwrap().unwrap().as_slice(), b"synthetic-key");
            let mut second = b"replacement-key".to_vec();
            write(&path, &mut second).unwrap();
            assert_eq!(read(&path).unwrap().unwrap().as_slice(), b"replacement-key");
            assert!(write(&path, &mut b"bad\nkey".to_vec()).is_err());
        }
    }
}
