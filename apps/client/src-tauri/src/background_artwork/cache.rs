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
fn write_file(dir: &Path, key: &str, bytes: &[u8]) -> Option<()> {
    if !valid_key(key) || bytes.len() > LIMIT {
        return None;
    }
    let dest = dir.join(key);
    if read_file(&dest).is_some() {
        return Some(());
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).ok()?;
    file.write_all(bytes).ok()?;
    file.as_file().sync_all().ok()?;
    file.persist(dest).ok()?;
    Some(())
}
fn entries(dir: &Path) -> Vec<(SystemTime, u64, PathBuf)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !valid_key(path.file_name()?.to_str()?) {
                return None;
            }
            let m = fs::symlink_metadata(&path).ok()?;
            (m.is_file() && ordinary(&m)).then_some((m.modified().ok()?, m.len(), path))
        })
        .collect()
}
fn prune(dir: &Path, budget: u64) {
    let mut files = entries(dir);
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
    if let Some(bytes) = read_file(&directory(profile, "pinned")?.join(key)) {
        return Some(bytes);
    }
    let dir = directory(profile, "cache")?;
    let path = dir.join(key);
    let bytes = read_file(&path)?;
    let _ = File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(SystemTime::now()));
    if pin {
        let _ = write_file(&directory(profile, "pinned")?, key, &bytes);
    }
    Some(bytes)
}
pub(super) fn save(profile: &Path, key: &str, bytes: &[u8], pin: bool) -> bool {
    let Ok(_lock) = LOCK.lock() else {
        return false;
    };
    let Some(dir) = directory(profile, if pin { "pinned" } else { "cache" }) else {
        return false;
    };
    if write_file(&dir, key, bytes).is_some() {
        if let Some(pending) = directory(profile, "pending") {
            let _ = fs::remove_file(pending.join(key));
        }
        if !pin {
            prune(&dir, BUDGET);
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
    let saved = write_file(&dir, key, bytes).is_some();
    prune(&dir, PENDING_BUDGET);
    saved
}
pub(super) fn next_pending(profile: &Path) -> Option<Vec<u8>> {
    let _lock = LOCK.lock().ok()?;
    let dir = directory(profile, "pending")?;
    let mut list = entries(&dir);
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
        save(&profile, &key, &bytes, false);
        assert!(next_pending(&profile).is_none());
        assert_eq!(read(&profile, &key, true), Some(bytes.clone()));
        prune(&directory(&profile, "cache").unwrap(), 0);
        assert_eq!(read(&profile, &key, false), Some(bytes));
        assert!(read(&other, &key, false).is_none());
    }
}
