//! Bounded raster files, never executable content. Cache files are profile-local;
//! managed sidecars use the real extension and never overwrite user files.
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use uuid::Uuid;

const LIMIT: usize = 512 * 1024;
const CACHE_BUDGET: u64 = 100 * 1024 * 1024;
const CACHE_TTL: Duration = Duration::from_secs(14 * 24 * 60 * 60);
pub(crate) const CLEANUP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
// Serialize cache reads/touches, writes and eviction within the native process.
static CACHE_LOCK: Mutex<()> = Mutex::new(());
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

fn cache_metadata(path: &Path) -> Option<fs::Metadata> {
    let stem = path.file_stem()?.to_str()?;
    if Uuid::parse_str(stem).is_err() || !EXTENSIONS.contains(&path.extension()?.to_str()?) {
        return None;
    }
    let metadata = fs::symlink_metadata(path).ok()?;
    (metadata.is_file() && ordinary(&metadata)).then_some(metadata)
}

fn expired(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .is_ok_and(|age| age >= CACHE_TTL)
}

fn touch(path: &Path) {
    // Do not rely on OS access-time updates (often disabled on Windows).
    if cache_metadata(path).is_some() {
        if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
            let _ = file.set_modified(SystemTime::now());
        }
    }
}

fn remove_expired(directory: &Path, stem: &str, now: SystemTime) {
    for ext in EXTENSIONS {
        let path = directory.join(format!("{stem}.{ext}"));
        if cache_metadata(&path)
            .is_some_and(|metadata| metadata.modified().is_ok_and(|time| expired(time, now)))
        {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) fn cache_read(profile: &Path, key: &str) -> Option<Vec<u8>> {
    let _guard = CACHE_LOCK.lock().ok()?;
    let directory = directory(profile)?;
    if !safe_directory(&directory) {
        return None;
    }
    let stem = key_name(key);
    remove_expired(&directory, &stem, SystemTime::now());
    let bytes = read_named(&directory, &stem)?;
    touch(&directory.join(format!("{stem}.{}", extension(&bytes)?)));
    Some(bytes)
}

pub(super) fn cache_write(profile: &Path, key: &str, bytes: &[u8]) -> bool {
    if bytes.len() > LIMIT || extension(bytes).is_none() {
        return false;
    }
    let Ok(_guard) = CACHE_LOCK.lock() else {
        return false;
    };
    let Some(directory) = directory(profile) else {
        return false;
    };
    if !directory.parent().is_some_and(safe_directory) {
        return false;
    }
    if fs::create_dir(&directory).is_err() && !safe_directory(&directory) {
        return false;
    }
    let stem = key_name(key);
    remove_expired(&directory, &stem, SystemTime::now());
    if let Some(existing) = read_named(&directory, &stem) {
        if let Some(ext) = extension(&existing) {
            touch(&directory.join(format!("{stem}.{ext}")));
        }
        return true;
    }
    if !write_named(&directory, &stem, bytes) {
        return false;
    }
    prune(&directory, SystemTime::now(), CACHE_BUDGET);
    true
}

pub(super) fn cache_remove(profile: &Path, key: &str) {
    let Ok(_guard) = CACHE_LOCK.lock() else {
        return;
    };
    let Some(directory) = directory(profile) else {
        return;
    };
    if !safe_directory(&directory) {
        return;
    }
    let stem = key_name(key);
    for ext in EXTENSIONS {
        let path = directory.join(format!("{stem}.{ext}"));
        if cache_metadata(&path).is_some() {
            let _ = fs::remove_file(path);
        }
    }
}

fn prune(directory: &Path, now: SystemTime, budget: u64) {
    if !safe_directory(directory) {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut total = 0_u64;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(metadata) = cache_metadata(&path) else {
            continue;
        };
        let modified = metadata.modified().ok();
        if modified.is_some_and(|time| expired(time, now)) && fs::remove_file(&path).is_ok() {
            continue;
        }
        let size = metadata.len();
        total = total.saturating_add(size);
        files.push((modified, path, size));
    }
    // Oldest last-use timestamp first; unknown timestamps sort before known ones.
    files.sort_unstable();
    for (_, path, size) in files {
        if total <= budget {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

#[cfg(windows)]
fn profile_directories(root: &Path) -> Vec<PathBuf> {
    crate::library::profile_db::location::profile_directories(root)
}

#[cfg(not(windows))]
fn profile_directories(root: &Path) -> Vec<PathBuf> {
    let profiles = root.join("profiles");
    if !safe_directory(&profiles) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(profiles) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| Uuid::parse_str(name).is_ok())
        })
        .map(|entry| entry.path())
        .collect()
}

pub(crate) fn maintain(root: &Path, stopped: impl Fn() -> bool) {
    // Resolve each active profile exactly once. A relocated profile must not
    // escape cache maintenance or cause the old backup to be modified.
    for directory in profile_directories(root) {
        if stopped() {
            return;
        }
        if !safe_directory(&directory) {
            continue;
        }
        let Ok(_guard) = CACHE_LOCK.lock() else {
            return;
        };
        prune(
            &directory.join("artwork-cache"),
            SystemTime::now(),
            CACHE_BUDGET,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    mod relocated;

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

    fn cached_file(profile: &Path, key: &str) -> PathBuf {
        directory(profile)
            .unwrap()
            .join(format!("{}.jpg", key_name(key)))
    }

    fn set_modified(path: &Path, time: SystemTime) {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    #[test]
    fn idle_expiry_uses_last_read_instead_of_download_date() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("sync.sqlite");
        let jpg = b"\xff\xd8\xfftest";
        assert!(cache_write(&profile, "recent", jpg));
        assert!(cache_write(&profile, "expired", jpg));
        let recent = cached_file(&profile, "recent");
        let old = cached_file(&profile, "expired");
        let now = SystemTime::now();
        set_modified(&recent, now - CACHE_TTL + Duration::from_secs(3600));
        set_modified(&old, now - CACHE_TTL - Duration::from_secs(3600));

        assert_eq!(
            cache_read(&profile, "recent").as_deref(),
            Some(jpg.as_slice())
        );
        assert!(fs::metadata(&recent).unwrap().modified().unwrap() > now - Duration::from_secs(60));
        assert!(cache_read(&profile, "expired").is_none());
        assert!(!old.exists());

        // The active file survives beyond its original expiry.
        let _guard = CACHE_LOCK.lock().unwrap();
        prune(
            &directory(&profile).unwrap(),
            now + Duration::from_secs(7200),
            CACHE_BUDGET,
        );
        assert!(recent.is_file());
    }

    #[test]
    fn byte_budget_evicts_least_recently_used_not_file_count() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("sync.sqlite");
        let jpg = b"\xff\xd8\xfftest";
        for key in ["old", "new", "active"] {
            assert!(cache_write(&profile, key, jpg));
        }
        let now = SystemTime::now();
        for (key, age) in [("old", 300), ("active", 200), ("new", 100)] {
            set_modified(&cached_file(&profile, key), now - Duration::from_secs(age));
        }
        assert!(cache_read(&profile, "active").is_some());
        let _guard = CACHE_LOCK.lock().unwrap();
        prune(
            &directory(&profile).unwrap(),
            SystemTime::now(),
            (jpg.len() * 2) as u64,
        );
        assert!(!cached_file(&profile, "old").exists());
        assert!(cached_file(&profile, "new").exists());
        assert!(cached_file(&profile, "active").exists());
    }

    #[test]
    fn maintenance_prunes_inactive_profiles_but_not_library_files() {
        let root = tempfile::tempdir().unwrap();
        let profiles = root.path().join("profiles");
        let jpg = b"\xff\xd8\xfftest";
        let stale = SystemTime::now() - CACHE_TTL - Duration::from_secs(3600);
        let mut paths = Vec::new();
        for _ in 0..2 {
            let folder = profiles.join(Uuid::new_v4().to_string());
            fs::create_dir_all(&folder).unwrap();
            let profile = folder.join("sync.sqlite");
            assert!(cache_write(&profile, "old", jpg));
            let cache = cached_file(&profile, "old");
            set_modified(&cache, stale);
            let permanent = folder.join("cover.jpg");
            fs::write(&permanent, jpg).unwrap();
            set_modified(&permanent, stale);
            let unrelated = directory(&profile).unwrap().join("notes.jpg");
            fs::write(&unrelated, jpg).unwrap();
            set_modified(&unrelated, stale);
            paths.push((cache, permanent, unrelated));
        }
        maintain(root.path(), || false);
        for (cache, permanent, unrelated) in paths {
            assert!(!cache.exists());
            assert!(permanent.is_file());
            assert!(unrelated.is_file());
        }
    }

    #[test]
    fn promoted_thumbnail_removal_is_scoped_to_its_cache_key() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("sync.sqlite");
        let jpg = b"\xff\xd8\xfftest";
        assert!(cache_write(&profile, "cover", jpg));
        assert!(cache_write(&profile, "artist", jpg));
        assert!(write_named(root.path(), "cover", jpg));
        cache_remove(&profile, "cover");
        assert!(cache_read(&profile, "cover").is_none());
        assert!(cache_read(&profile, "artist").is_some());
        assert_eq!(
            read_named(root.path(), "cover").as_deref(),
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
