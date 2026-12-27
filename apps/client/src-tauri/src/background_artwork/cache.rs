//! Profile-local derived background cache. Pinned downloaded-track images
//! survive offline travel; other images are evicted by last access.
use super::{bitmap, digest, LIMIT};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};
const BUDGET: u64 = 256 * 1024 * 1024;
const PENDING_BUDGET: u64 = 256 * 1024 * 1024;
static LOCK: Mutex<()> = Mutex::new(());

pub(super) fn ordinary(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}

pub(super) fn directory(profile: &Path, kind: &str) -> Option<PathBuf> {
    let root = profile.parent()?.join("background-artwork").join(kind);
    fs::create_dir_all(&root).ok()?;
    root.ancestors()
        .filter(|p| !p.as_os_str().is_empty())
        .all(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && ordinary(&m)))
        .then_some(root)
}
fn valid_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn read_file(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || !ordinary(&meta) || meta.len() > LIMIT as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > LIMIT {
        return None;
    }
    bitmap(&bytes)?;
    Some(bytes)
}
fn ready_path(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.webp"))
}
fn read_ready(dir: &Path, key: &str) -> Option<(Vec<u8>, PathBuf)> {
    // Older clients wrote extensionless ready images. Keep them readable offline.
    [ready_path(dir, key), dir.join(key)]
        .into_iter()
        .find_map(|path| {
            let bytes = read_file(&path)?;
            (image::guess_format(&bytes).ok() == Some(image::ImageFormat::WebP))
                .then_some((bytes, path))
        })
}
fn write_file(dir: &Path, key: &str, bytes: &[u8], ready: bool) -> Option<()> {
    if !valid_key(key) || bytes.len() > LIMIT {
        return None;
    }
    let dest = if ready {
        if image::guess_format(bytes).ok() != Some(image::ImageFormat::WebP) {
            return None;
        }
        ready_path(dir, key)
    } else {
        dir.join(key)
    };
    if read_file(&dest).is_some_and(|existing| {
        !ready || image::guess_format(&existing).ok() == Some(image::ImageFormat::WebP)
    }) {
        return Some(());
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).ok()?;
    file.write_all(bytes).ok()?;
    file.as_file().sync_all().ok()?;
    file.persist(dest).ok()?;
    Some(())
}
fn entries(dir: &Path, ready: bool) -> Vec<(SystemTime, u64, PathBuf)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?;
            let key = if ready {
                name.strip_suffix(".webp").unwrap_or(name)
            } else {
                name
            };
            if !valid_key(key) {
                return None;
            }
            let m = fs::symlink_metadata(&path).ok()?;
            (m.is_file() && ordinary(&m)).then_some((m.modified().ok()?, m.len(), path))
        })
        .collect()
}
fn prune(dir: &Path, budget: u64, ready: bool) {
    let mut files = entries(dir, ready);
    files.sort_by_key(|e| e.0);
    let mut total = files.iter().fold(0u64, |n, e| n.saturating_add(e.1));
    for (_, size, path) in files {
        if total <= budget {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}
pub(super) fn read(profile: &Path, key: &str, pin: bool) -> Option<Vec<u8>> {
    let _lock = LOCK.lock().ok()?;
    if !valid_key(key) {
        return None;
    }
    if let Some((bytes, _)) = read_ready(&directory(profile, "pinned")?, key) {
        return Some(bytes);
    }
    let dir = directory(profile, "cache")?;
    let (bytes, path) = read_ready(&dir, key)?;
    let _ = File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(SystemTime::now()));
    if pin {
        let _ = write_file(&directory(profile, "pinned")?, key, &bytes, true);
    }
    Some(bytes)
}
/// Read a local preview without creating work or pinning a cache entry.
pub(super) fn preview(profile: &Path, key: &str) -> Option<Vec<u8>> {
    let _lock = LOCK.lock().ok()?;
    if !valid_key(key) {
        return None;
    }
    let pending = directory(profile, "pending")
        .and_then(|dir| read_file(&dir.join(key)))
        .filter(|bytes| digest(bytes) == key);
    let bytes = pending.or_else(|| {
        ["pinned", "cache"]
            .into_iter()
            .find_map(|kind| read_ready(&directory(profile, kind)?, key).map(|(bytes, _)| bytes))
    })?;
    super::metadata::thumbnail(&bytes)
}
pub(super) fn save(profile: &Path, key: &str, bytes: &[u8], pin: bool) -> bool {
    let Ok(_lock) = LOCK.lock() else {
        return false;
    };
    let Some(dir) = directory(profile, if pin { "pinned" } else { "cache" }) else {
        return false;
    };
    if write_file(&dir, key, bytes, true).is_some() {
        if let Some(pending) = directory(profile, "pending") {
            let _ = fs::remove_file(pending.join(key));
        }
        if !pin {
            prune(&dir, BUDGET, true);
        }
        true
    } else {
        false
    }
}
pub(super) fn pending(profile: &Path, key: &str, bytes: &[u8]) -> bool {
    let Ok(_lock) = LOCK.lock() else {
        return false;
    };
    let Some(dir) = directory(profile, "pending") else {
        return false;
    };
    let saved = write_file(&dir, key, bytes, false).is_some();
    prune(&dir, PENDING_BUDGET, false);
    saved
}
pub(super) fn next_pending(profile: &Path) -> Option<Vec<u8>> {
    let _lock = LOCK.lock().ok()?;
    let dir = directory(profile, "pending")?;
    let mut list = entries(&dir, false);
    list.sort_by_key(|e| e.0);
    for (_, _, path) in list {
        if let Some(bytes) = read_file(&path) {
            if path.file_name()?.to_str()? == digest(&bytes) {
                // Rotate pending work so one slow image cannot block others.
                let _ = File::options()
                    .write(true)
                    .open(path)
                    .and_then(|f| f.set_modified(SystemTime::now()));
                return Some(bytes);
            }
        }
        let _ = fs::remove_file(path);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    fn image() -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(32, 32)
            .write_to(&mut bytes, image::ImageFormat::WebP)
            .unwrap();
        bytes.into_inner()
    }
    #[test]
    fn pinned_background_survives_transient_cache_eviction_and_clears_pending() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile").join("sync.sqlite");
        let other = root.path().join("another").join("sync.sqlite");
        let bytes = image();
        let key = digest(&bytes);
        pending(&profile, &key, &bytes);
        assert_eq!(next_pending(&profile), Some(bytes.clone()));
        assert!(next_pending(&other).is_none());
        assert!(save(&profile, &key, &bytes, false));
        let cached = directory(&profile, "cache")
            .unwrap()
            .join(format!("{key}.webp"));
        assert_eq!(fs::read(cached).unwrap(), bytes);
        assert!(next_pending(&profile).is_none());
        assert_eq!(read(&profile, &key, true), Some(bytes.clone()));
        let pinned = directory(&profile, "pinned")
            .unwrap()
            .join(format!("{key}.webp"));
        assert_eq!(fs::read(pinned).unwrap(), bytes);
        prune(&directory(&profile, "cache").unwrap(), 0, true);
        assert_eq!(read(&profile, &key, false), Some(bytes));
        assert!(read(&other, &key, false).is_none());
    }
    #[test]
    fn legacy_extensionless_ready_files_remain_readable_and_count_toward_budget() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile").join("sync.sqlite");
        let bytes = image();
        let key = digest(&bytes);
        let cache_dir = directory(&profile, "cache").unwrap();
        let pinned_dir = directory(&profile, "pinned").unwrap();
        fs::write(cache_dir.join(&key), &bytes).unwrap();

        assert_eq!(read(&profile, &key, true), Some(bytes.clone()));
        assert_eq!(
            fs::read(pinned_dir.join(format!("{key}.webp"))).unwrap(),
            bytes
        );

        let legacy_key = "a".repeat(64);
        fs::write(pinned_dir.join(&legacy_key), &bytes).unwrap();
        assert_eq!(read(&profile, &legacy_key, false), Some(bytes.clone()));
        let ready_key = "b".repeat(64);
        assert!(save(&profile, &ready_key, &bytes, false));
        assert_eq!(read(&profile, &ready_key, false), Some(bytes.clone()));
        prune(&cache_dir, 0, true);
        assert!(!cache_dir.join(&key).exists());
        assert!(!cache_dir.join(format!("{ready_key}.webp")).exists());
        assert!(pinned_dir.join(&legacy_key).exists());
    }
    #[test]
    fn pending_original_keeps_its_identity_until_pinned_webp_is_saved() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile").join("sync.sqlite");
        let mut original = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(32, 32)
            .write_to(&mut original, image::ImageFormat::Png)
            .unwrap();
        let original = original.into_inner();
        let key = digest(&original);
        assert!(pending(&profile, &key, &original));
        let pending_file = directory(&profile, "pending").unwrap().join(&key);
        assert_eq!(fs::read(&pending_file).unwrap(), original);
        assert!(!save(&profile, &key, &original, true));
        assert_eq!(next_pending(&profile), Some(original));

        let output = image();
        assert!(save(&profile, &key, &output, true));
        let pinned = directory(&profile, "pinned")
            .unwrap()
            .join(format!("{key}.webp"));
        assert_eq!(fs::read(pinned).unwrap(), output);
        assert!(!pending_file.exists());
        assert_eq!(read(&profile, &key, false), Some(output));
    }
}
