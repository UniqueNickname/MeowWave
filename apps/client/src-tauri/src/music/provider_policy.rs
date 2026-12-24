//! Device settings live beside the matching offline profile, never on Server.
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

use crate::auth::AuthClient;
use meowwave_native_music::provider_registry::{
    central::SourceOperation,
    policy::{DeviceSourcePolicies, ProviderPolicy},
};

use crate::library::local_profile::ProfileScope;

const MAX_BYTES: u64 = 4096;

pub(crate) async fn load(scope: &ProfileScope) -> DeviceSourcePolicies {
    let path = settings_path(scope);
    tauri::async_runtime::spawn_blocking(move || read(&path).0)
        .await
        .unwrap_or_else(|_| DeviceSourcePolicies::unavailable())
}

pub(crate) async fn effective(
    auth: &AuthClient,
    scope: &ProfileScope,
    operation: SourceOperation,
) -> ProviderPolicy {
    let policies = effective_all(auth, scope).await;
    match operation {
        SourceOperation::Playback => policies.playback,
        SourceOperation::Download => policies.download,
        _ => ProviderPolicy::unavailable(),
    }
}

pub(crate) async fn effective_all(auth: &AuthClient, scope: &ProfileScope) -> DeviceSourcePolicies {
    let snapshot = super::central_policy::fresh(auth).await;
    // A device setting may change while the server request is in flight.
    let device = load(scope).await;
    if crate::library::local_profile::profile_scope(auth)
        .await
        .ok()
        .as_ref()
        != Some(scope)
    {
        return DeviceSourcePolicies::unavailable();
    }
    device.intersect(&snapshot)
}

fn settings_path(scope: &ProfileScope) -> std::path::PathBuf {
    scope
        .path
        .with_file_name(format!("audio-sources-{}.json", scope.device))
}

pub(super) async fn read_status(scope: &ProfileScope) -> (DeviceSourcePolicies, bool) {
    let path = settings_path(scope);
    tauri::async_runtime::spawn_blocking(move || read(&path))
        .await
        .unwrap_or_else(|_| (DeviceSourcePolicies::unavailable(), true))
}

pub(super) async fn save(
    scope: &ProfileScope,
    policy: DeviceSourcePolicies,
) -> Result<(), &'static str> {
    let path = settings_path(scope);
    tauri::async_runtime::spawn_blocking(move || write(&path, &policy))
        .await
        .map_err(|_| "SOURCE_SETTINGS_IO")?
        .map_err(|_| "SOURCE_SETTINGS_IO")
}

fn write(path: &Path, policy: &DeviceSourcePolicies) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing profile directory"))?;
    fs::create_dir_all(parent)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || is_reparse_point(&meta) => {
            return Err(io::Error::other("invalid settings destination"));
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let bytes = serde_json::to_vec(policy)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("settings size limit"));
    }
    let mut part = tempfile::NamedTempFile::new_in(parent)?;
    part.write_all(&bytes)?;
    part.as_file().sync_all()?;
    part.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn read(path: &Path) -> (DeviceSourcePolicies, bool) {
    let file = match fs::symlink_metadata(path) {
        Ok(metadata)
            if metadata.is_file()
                && metadata.len() <= MAX_BYTES
                && !is_reparse_point(&metadata) =>
        {
            use std::os::windows::fs::OpenOptionsExt;
            const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(OPEN_REPARSE_POINT)
                .open(path)
                .and_then(|file| {
                    let metadata = file.metadata()?;
                    if !metadata.is_file() || is_reparse_point(&metadata) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "invalid settings file",
                        ));
                    }
                    Ok(file)
                })
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return (DeviceSourcePolicies::factory_defaults(), false);
        }
        _ => return (DeviceSourcePolicies::unavailable(), true),
    };
    let mut bytes = Vec::new();
    let read = file.and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes));
    if read.is_err() || bytes.len() as u64 > MAX_BYTES {
        return (DeviceSourcePolicies::unavailable(), true);
    }
    serde_json::from_slice(&bytes).map_or_else(
        |_| (DeviceSourcePolicies::unavailable(), true),
        |value| (value, false),
    )
}

fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::MusicProvider;

    #[test]
    fn saved_policy_replaces_atomically_and_is_scoped_to_device_and_profile() {
        let folder = tempfile::tempdir().unwrap();
        let scope = ProfileScope {
            path: folder.path().join("profile/sync.sqlite"),
            device: uuid::Uuid::new_v4(),
        };
        let other_device = ProfileScope {
            device: uuid::Uuid::new_v4(),
            ..scope.clone()
        };
        let other_profile = ProfileScope {
            path: folder.path().join("other/sync.sqlite"),
            ..scope.clone()
        };
        let policy = serde_json::from_str(
            r#"{"playback":{"youtube":{"enabled":false}},"download":{"youtube":{"priority":2}}}"#,
        )
        .unwrap();
        write(&settings_path(&scope), &policy).unwrap();
        assert!(!read(&settings_path(&scope))
            .0
            .playback
            .enabled(MusicProvider::Youtube));
        assert_eq!(
            read(&settings_path(&scope))
                .0
                .download
                .priority(MusicProvider::Youtube),
            2
        );
        for excluded in [other_device, other_profile] {
            assert!(read(&settings_path(&excluded))
                .0
                .playback
                .enabled(MusicProvider::Youtube));
        }
        write(&settings_path(&scope), &DeviceSourcePolicies::default()).unwrap();
        assert!(read(&settings_path(&scope))
            .0
            .playback
            .enabled(MusicProvider::Youtube));
    }

    #[test]
    fn missing_defaults_and_invalid_configuration_does_not_enable_network() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("device.json");
        let (fresh, invalid) = read(&path);
        assert!(!invalid);
        assert!(!path.exists());
        assert_eq!(fresh.playback.priority(MusicProvider::HitmosFm), 0);
        assert_eq!(fresh.download.priority(MusicProvider::Monochrome), 0);
        assert_eq!(fresh.download.priority(MusicProvider::Flacora), 1);
        assert_eq!(fresh.download.priority(MusicProvider::Bandcamp), 2);
        assert!(fresh.playback.enabled(MusicProvider::Youtube));
        fs::write(&path, r#"{"playback":{"youtube":{"enabled":false}}}"#).unwrap();
        assert!(!read(&path).0.playback.enabled(MusicProvider::Youtube));
        assert!(read(&path).0.download.enabled(MusicProvider::Youtube));
        assert_eq!(
            read(&path).0.download.priority(MusicProvider::Bandcamp),
            256
        );
        fs::write(&path, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
        assert!(!read(&path).0.download.enabled(MusicProvider::Youtube));
    }
}
