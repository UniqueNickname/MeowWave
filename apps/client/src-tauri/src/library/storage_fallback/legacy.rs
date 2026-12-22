//! Read old, explicitly selected local links without copying or changing them.
use std::{
    ffi::OsString,
    fs,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
};

use super::{hash_locked, hex_digest, open_locked, LocalCopy, FILE_ATTRIBUTE_REPARSE_POINT};

fn decode(bytes: &[u8]) -> Option<PathBuf> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let wide: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    if wide.contains(&0) {
        return None;
    }
    Some(PathBuf::from(OsString::from_wide(&wide)))
}

fn supported_path(path: &Path) -> bool {
    path.is_absolute()
        && matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
        && !path.components().any(|part| part == Component::ParentDir)
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ["m4a", "mp3", "flac", "wav", "aac", "ogg", "opus"]
                    .iter()
                    .any(|supported| ext.eq_ignore_ascii_case(supported))
            })
}

pub(super) fn safe_path(bytes: &[u8]) -> Option<PathBuf> {
    let path = decode(bytes)?;
    if !supported_path(&path)
        || path.ancestors().any(|parent| {
            fs::symlink_metadata(parent).map_or(true, |info| {
                info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            })
        })
    {
        return None;
    }
    Some(path)
}

pub(super) fn prepare(bytes: &[u8]) -> Option<LocalCopy> {
    let path = safe_path(bytes)?;
    let mut file = open_locked(&path)?;
    // The link was explicitly selected for this recording. Keep the actual
    // duration, including manually approved edits, not the catalog estimate.
    let duration_ms = crate::downloads::inspect_with_duration(&path, None).ok()?;
    let size = i64::try_from(file.metadata().ok()?.len()).ok()?;
    let digest = hex_digest(&hash_locked(&mut file)?)?;
    Some(LocalCopy {
        file,
        size,
        digest,
        duration_ms,
        origin_header: None,
        declared_origin_header: None,
        local_file: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[test]
    fn only_explicit_local_audio_paths_are_eligible() {
        let path = Path::new(r"C:\Music\Track.MP3");
        let bytes: Vec<u8> = path
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode(&bytes).unwrap(), path);
        assert!(supported_path(path));
        assert!(supported_path(Path::new(r"C:\Music\track.opus")));
        assert!(supported_path(Path::new(r"C:\Music\track.aac")));
        assert!(!supported_path(Path::new(r"\\server\share\track.mp3")));
        assert!(!supported_path(Path::new(r"C:\Music\..\track.mp3")));
        assert!(!supported_path(Path::new(r"C:\Music\track.txt")));
        assert!(!supported_path(Path::new("track.mp3")));
        assert!(decode(&[1]).is_none());
        assert!(decode(&[0, 0]).is_none());
    }
}
