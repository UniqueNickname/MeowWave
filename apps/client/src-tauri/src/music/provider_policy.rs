//! Device settings live beside the matching offline profile, never on Server.
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

use meowwave_native_music::provider_registry::policy::DeviceSourcePolicies;

use crate::library::local_profile::ProfileScope;

const MAX_BYTES: u64 = 4096;

pub(crate) async fn load(scope: &ProfileScope) -> DeviceSourcePolicies {
    let path = scope
        .path
        .with_file_name(format!("audio-sources-{}.json", scope.device));
    tauri::async_runtime::spawn_blocking(move || read(&path))
        .await
        .unwrap_or_else(|_| DeviceSourcePolicies::unavailable())
}

fn read(path: &Path) -> DeviceSourcePolicies {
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
            return DeviceSourcePolicies::default();
        }
        _ => return DeviceSourcePolicies::unavailable(),
    };
    let mut bytes = Vec::new();
    let read = file.and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes));
    if read.is_err() || bytes.len() as u64 > MAX_BYTES {
        return DeviceSourcePolicies::unavailable();
    }
    serde_json::from_slice(&bytes).unwrap_or_else(|_| DeviceSourcePolicies::unavailable())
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
    fn missing_defaults_and_invalid_configuration_does_not_enable_network() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("device.json");
        assert!(read(&path).playback.enabled(MusicProvider::Youtube));
        fs::write(&path, r#"{"playback":{"youtube":{"enabled":false}}}"#).unwrap();
        assert!(!read(&path).playback.enabled(MusicProvider::Youtube));
        assert!(read(&path).download.enabled(MusicProvider::Youtube));
        fs::write(&path, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
        assert!(!read(&path).download.enabled(MusicProvider::Youtube));
    }
}
