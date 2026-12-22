//! Bounded profile-local diagnostics. Never record tickets, URLs, source bytes,
//! auth tokens or arbitrary server response bodies.
use super::cache;
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: u64 = 512 * 1024;
const REPEAT_INTERVAL: Duration = Duration::from_secs(30);
type Recent = HashMap<(PathBuf, String), Instant>;
static RECENT: OnceLock<Mutex<Recent>> = OnceLock::new();

fn timestamp() -> String {
    #[cfg(windows)]
    if let Ok(value) =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)
    {
        return value;
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string()
}

fn safe_file(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.is_file() && cache::ordinary(&meta),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

pub(super) fn note(profile: &Path, event: &str) {
    let Some(directory) = cache::directory(profile, "") else {
        return;
    };
    let Some(mut recent) = RECENT.get_or_init(Default::default).lock().ok() else {
        return;
    };
    // One bounded, printable line, with no untrusted raw payloads.
    let message: String = event
        .chars()
        .take(1500)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let now = Instant::now();
    recent.retain(|_, at| now.duration_since(*at) < REPEAT_INTERVAL);
    let key = (directory.clone(), message.clone());
    if recent.contains_key(&key) {
        return;
    }
    if recent.len() >= 512 {
        recent.clear();
    }
    let path = directory.join("upscale.log");
    let previous = directory.join("upscale.previous.log");
    if !safe_file(&path) || !safe_file(&previous) {
        return;
    }
    if fs::metadata(&path).is_ok_and(|meta| meta.len() >= MAX_BYTES) {
        let _ = fs::remove_file(&previous);
        if fs::rename(&path, &previous).is_err() {
            return;
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        if writeln!(file, "{} {}", timestamp(), message).is_ok() {
            recent.insert(key, now);
        }
    }
}

pub(super) fn short_key(key: &str) -> &str {
    key.get(..12).unwrap_or("invalid")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_logs_are_separate_bounded_and_repeats_are_coalesced() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a").join("sync.sqlite");
        let b = root.path().join("b").join("sync.sqlite");
        note(&a, "worker idle");
        note(&a, "worker idle");
        note(&a, "ready\n512");
        let path = cache::directory(&a, "").unwrap().join("upscale.log");
        let log = fs::read_to_string(&path).unwrap();
        assert_eq!(log.lines().count(), 2);
        assert!(log.contains("ready 512"));
        assert!(!cache::directory(&b, "")
            .unwrap()
            .join("upscale.log")
            .exists());
        fs::write(&path, vec![b'x'; MAX_BYTES as usize]).unwrap();
        note(&a, "rotate");
        assert!(fs::read_to_string(&path).unwrap().contains("rotate"));
        assert_eq!(
            fs::metadata(path.with_file_name("upscale.previous.log"))
                .unwrap()
                .len(),
            MAX_BYTES
        );
    }
}
