//! Bounded raster files, never executable content. Cache files are profile-local;
//! managed sidecars use the real extension and never overwrite user files.
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use uuid::Uuid;

const LIMIT: usize = 512 * 1024;
const MAX_ENTRIES: usize = 256;
const EXTENSIONS: [&str; 3] = ["webp", "jpg", "png"];

pub(crate) fn mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() >= 12
        && bytes.starts_with(b"RIFF")
        && &bytes[8..12] == b"WEBP"
        && u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize == bytes.len() - 8
    {
        Some("image/webp")
    } else {
        None
    }
}

fn extension(bytes: &[u8]) -> Option<&'static str> {
    match mime(bytes)? {
        "image/jpeg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

pub(crate) fn decode(value: &str) -> Option<Vec<u8>> {
    if value.len() > 700_000 {
        return None;
    }
    let (prefix, encoded) = value.split_once(";base64,")?;
    let bytes = STANDARD.decode(encoded).ok()?;
    (bytes.len() <= LIMIT
        && mime(&bytes).is_some_and(|kind| prefix.strip_prefix("data:") == Some(kind)))
    .then_some(bytes)
}

pub(crate) fn data_url(bytes: &[u8]) -> Option<String> {
    if bytes.len() > LIMIT {
        return None;
    }
    Some(format!(
        "data:{};base64,{}",
        mime(bytes)?,
        STANDARD.encode(bytes)
    ))
}

fn ordinary(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}

fn safe_directory(directory: &Path) -> bool {
    directory
        .ancestors()
        .filter(|path| !path.as_os_str().is_empty())
        .all(|path| {
            fs::symlink_metadata(path)
                .is_ok_and(|metadata| metadata.is_dir() && ordinary(&metadata))
        })
}

pub(crate) fn read_named(directory: &Path, stem: &str) -> Option<Vec<u8>> {
    if !safe_directory(directory) {
        return None;
    }
    for ext in EXTENSIONS {
        let path = directory.join(format!("{stem}.{ext}"));
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || !ordinary(&metadata) || metadata.len() > LIMIT as u64 {
            continue;
        }
        let mut bytes = Vec::new();
        if File::open(path)
            .and_then(|file| file.take(LIMIT as u64 + 1).read_to_end(&mut bytes))
            .is_ok()
            && bytes.len() <= LIMIT
            && extension(&bytes) == Some(ext)
        {
            return Some(bytes);
        }
    }
    None
}

pub(crate) fn write_named(directory: &Path, stem: &str, bytes: &[u8]) -> bool {
    let Some(ext) = extension(bytes) else {
        return false;
    };
    if bytes.len() > LIMIT || !safe_directory(directory) {
        return false;
    }
    if read_named(directory, stem).is_some() {
        return true;
    }
    let Ok(mut part) = tempfile::Builder::new()
        .suffix(".part")
        .tempfile_in(directory)
    else {
        return false;
    };
    if part
        .write_all(bytes)
        .and_then(|_| part.as_file().sync_all())
        .is_err()
    {
        return false;
    }
    part.persist_noclobber(directory.join(format!("{stem}.{ext}")))
        .is_ok()
        || read_named(directory, stem).is_some()
}

fn directory(profile: &Path) -> Option<PathBuf> {
    Some(profile.parent()?.join("artwork-cache"))
}

pub(crate) fn key_name(key: &str) -> String {
    Uuid::new_v5(&Uuid::NAMESPACE_URL, key.as_bytes()).to_string()
}

pub(super) fn cache_read(profile: &Path, key: &str) -> Option<Vec<u8>> {
    read_named(&directory(profile)?, &key_name(key))
}

pub(super) fn cache_write(profile: &Path, key: &str, bytes: &[u8]) -> bool {
    let Some(directory) = directory(profile) else {
        return false;
    };
    if !directory.parent().is_some_and(safe_directory) {
        return false;
    }
    if fs::create_dir(&directory).is_err() && !safe_directory(&directory) {
        return false;
    }
    if !write_named(&directory, &key_name(key), bytes) {
        return false;
    }
    prune(&directory);
    true
}

fn prune(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let stem = path.file_stem()?.to_str()?;
            if Uuid::parse_str(stem).is_err() || !EXTENSIONS.contains(&path.extension()?.to_str()?)
            {
                return None;
            }
            let metadata = fs::symlink_metadata(&path).ok()?;
            (metadata.is_file() && ordinary(&metadata)).then(|| (metadata.modified().ok(), path))
        })
        .collect();
    files.sort_unstable();
    let excess = files.len().saturating_sub(MAX_ENTRIES);
    for (_, path) in files.into_iter().take(excess) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_cache_survives_reopen_and_uses_actual_extension() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("sync.sqlite");
        let jpg = b"\xff\xd8\xfftest";
        assert!(cache_write(&profile, "first", jpg));
        assert_eq!(
            cache_read(&profile, "first").as_deref(),
            Some(jpg.as_slice())
        );
        assert!(root
            .path()
            .join("artwork-cache")
            .join(format!("{}.jpg", key_name("first")))
            .is_file());
        assert!(cache_read(&profile, "other").is_none());
        assert!(!cache_write(&profile, "invalid", b"<svg/>"));
        assert_eq!(
            decode(&data_url(jpg).unwrap()).as_deref(),
            Some(jpg.as_slice())
        );
    }

    #[test]
    fn sidecars_never_overwrite_existing_images() {
        let root = tempfile::tempdir().unwrap();
        assert!(write_named(root.path(), "cover", b"\xff\xd8\xfffirst"));
        assert!(write_named(root.path(), "cover", b"\xff\xd8\xffsecond"));
        assert_eq!(
            fs::read(root.path().join("cover.jpg")).unwrap(),
            b"\xff\xd8\xfffirst"
        );
        assert!(write_named(
            root.path(),
            "artist",
            b"\x89PNG\r\n\x1a\nfixture"
        ));
        assert!(root.path().join("artist.png").is_file());
    }
}
