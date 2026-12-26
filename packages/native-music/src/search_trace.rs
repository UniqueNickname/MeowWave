//! Opt-in, bounded, profile-local audio search diagnostics. Never store raw
//! extractor output, stream URLs, credentials or file paths.
use std::{
    cell::RefCell,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};

use crate::{matching::duration_matches, ExternalTrack, MusicProvider};

const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;
static WRITES: Mutex<()> = Mutex::new(());
thread_local! {
    static ACTIVE: RefCell<Option<SearchTrace>> = const { RefCell::new(None) };
}

pub fn enabled() -> bool {
    std::env::var("MEOWWAVE_AUDIO_SEARCH_DEBUG").is_ok_and(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

#[derive(Clone)]
pub struct SearchTrace {
    path: PathBuf,
    title: String,
    artist: String,
    expected_ms: Option<u64>,
}

impl SearchTrace {
    pub fn new(
        profile_database: &Path,
        title: &str,
        artist: &str,
        expected_ms: Option<u64>,
    ) -> Option<Self> {
        if !enabled() {
            return None;
        }
        let directory = profile_database.parent()?.join("audio-search-logs");
        Some(Self::at(&directory, title, artist, expected_ms))
    }

    #[cfg(test)]
    pub(crate) fn for_test(directory: &Path) -> Self {
        Self::at(directory, "Synthetic Song", "Synthetic Artist", Some(2000))
    }

    fn at(directory: &Path, title: &str, artist: &str, expected_ms: Option<u64>) -> Self {
        let title = label(title, 300);
        let artist = label(artist, 128);
        let duration = expected_ms.map_or_else(|| "unknown".into(), |ms| format!("{ms}ms"));
        let filename = format!(
            "{} — {} — {duration}.log",
            component(&title, 76, 130),
            component(&artist, 44, 70),
        );
        Self {
            path: directory.join(filename),
            title,
            artist,
            expected_ms,
        }
    }

    // Best effort: diagnostics never change the result of a music operation.
    // Append complete JSON lines and retain the previous bounded segment.
    pub fn record(&self, stage: &str, fields: Value) {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_millis() as u64);
        let line = json!({
            "timestamp_ms": timestamp_ms,
            "stage": stage,
            "track": {"title": self.title, "artist": self.artist, "expected_ms": self.expected_ms},
            "details": fields,
        });
        let Ok(mut bytes) = serde_json::to_vec(&line) else {
            return;
        };
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_LOG_BYTES {
            return;
        }
        let Ok(_lock) = WRITES.lock() else {
            return;
        };
        let Some(directory) = self.path.parent() else {
            return;
        };
        if fs::create_dir_all(directory).is_err() {
            return;
        }
        if fs::metadata(&self.path)
            .is_ok_and(|meta| meta.len() + bytes.len() as u64 > MAX_LOG_BYTES)
        {
            let previous = self.path.with_extension("previous.log");
            let _ = fs::remove_file(&previous);
            if fs::rename(&self.path, previous).is_err() {
                return;
            }
        }
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = file.write_all(&bytes);
        }
    }
}

// Install context only on a synchronous worker thread. Restore it even if
// a nested call panics; never keep thread-local state across async awaits.
pub fn scoped<T>(trace: Option<&SearchTrace>, operation: impl FnOnce() -> T) -> T {
    struct Restore(Option<SearchTrace>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE.with(|active| active.replace(self.0.take()));
        }
    }
    let previous = ACTIVE.with(|active| active.replace(trace.cloned()));
    let _restore = Restore(previous);
    operation()
}

pub fn event(stage: &str, fields: impl FnOnce() -> Value) {
    ACTIVE.with(|active| {
        if let Some(trace) = active.borrow().as_ref() {
            trace.record(stage, fields());
        }
    });
}

pub fn label(value: &str, max: usize) -> String {
    // Metadata labels can contain arbitrary user-provided text. Do not copy
    // URLs, including signed media links, or absolute paths into diagnostics.
    let is_path = |part: &str| {
        let token = part.trim_start_matches(['(', '[', '"', '\'']);
        let drive_path = matches!(token.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic());
        token.strip_prefix('/').is_some_and(|path| !path.is_empty())
            || token
                .strip_prefix(r"\\")
                .is_some_and(|path| !path.is_empty())
            || drive_path
    };
    if value.split_whitespace().any(is_path) {
        return "[path omitted]".chars().take(max).collect();
    }
    value
        .split_inclusive(char::is_whitespace)
        .map(|part| {
            if part.contains("://") {
                "[url omitted] "
            } else {
                part
            }
        })
        .flat_map(str::chars)
        .filter(|ch| !ch.is_control())
        .take(max)
        .collect()
}

fn component(value: &str, max_units: usize, max_bytes: usize) -> String {
    let mut result = String::new();
    let mut units = 0;
    for ch in value.chars() {
        let ch = if ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        {
            '_'
        } else {
            ch
        };
        units += ch.len_utf16();
        if units > max_units || result.len() + ch.len_utf8() > max_bytes {
            break;
        }
        result.push(ch);
    }
    let result = result.trim_matches(|ch: char| ch.is_whitespace() || ch == '.');
    let stem = result
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit();
    if result.is_empty() {
        "Unknown".into()
    } else if reserved {
        format!("_{result}")
    } else {
        result.to_owned()
    }
}

pub fn source_id(provider: MusicProvider, id: &str) -> Option<&str> {
    provider.valid_id(id).then_some(id)
}

pub fn candidate_fields(track: &ExternalTrack) -> Value {
    json!({
        "provider": track.provider,
        "external_id": source_id(track.provider, &track.external_id),
        "title": label(&track.title, 300),
        "channel": track.channel.as_deref().map(|name| label(name, 300)),
        "artists": track.artists.iter().take(20).map(|name| label(name, 128)).collect::<Vec<_>>(),
        "duration_ms": track.duration_ms,
    })
}

/// The caller supplies the real matcher's identity result with duration
/// substituted, not a second approximate matching algorithm.
pub fn match_fields(
    track: &ExternalTrack,
    expected_ms: u64,
    identity_matches: bool,
    invalid_metadata: Option<&str>,
    matched: bool,
) -> Value {
    let duration_ok = track
        .duration_ms
        .is_some_and(|actual| duration_matches(expected_ms, actual));
    let reason = if matched {
        "matched"
    } else if let Some(reason) = invalid_metadata {
        reason
    } else if track.duration_ms.is_none() {
        "missing_duration"
    } else if !identity_matches && !duration_ok {
        "identity_and_duration_mismatch"
    } else if !identity_matches {
        "artist_title_or_version_mismatch"
    } else if !duration_ok {
        "duration_mismatch"
    } else {
        "not_matched"
    };
    json!({
        "candidate": candidate_fields(track),
        "matched": matched,
        "reason": reason,
        "identity_matches": identity_matches,
        "duration_matches": duration_ok,
        "expected_ms": expected_ms,
        "difference_ms": track.duration_ms.and_then(|actual| {
            i64::try_from(actual).ok()?.checked_sub(i64::try_from(expected_ms).ok()?)
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_labels_omit_ephemeral_urls_and_absolute_paths() {
        let url = "Title https://media.invalid/stream?token=sensitive";
        assert_eq!(label(url, 300), "Title [url omitted] ");
        for raw in [
            r"Title C:\Users\private file.mp3",
            "Title /home/profile/private file.mp3",
            r"Title \\share\private file.mp3",
        ] {
            assert_eq!(label(raw, 300), "[path omitted]");
        }
    }

    #[test]
    fn track_names_are_windows_safe_and_unicode_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let trace = SearchTrace::at(dir.path(), "アイドル: / \\ * ?", "YOASOBI", Some(213_000));
        let name = trace.path.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("アイドル"));
        assert!(name.contains("YOASOBI"));
        assert!(!name.contains([':', '/', '\\', '*', '?']));
        assert_eq!(trace.path.parent(), Some(dir.path()));
        assert_eq!(component("CON.txt", 30, 60), "_CON.txt");
        assert_eq!(component("...", 30, 60), "Unknown");
        assert!(!label("track https://example.test/?token=secret", 300).contains("secret"));
    }

    #[test]
    fn long_unicode_names_fit_linux_and_windows_even_when_rotated() {
        let dir = tempfile::tempdir().unwrap();
        let trace = SearchTrace::at(
            dir.path(),
            &"音".repeat(300),
            &"楽".repeat(128),
            Some(180_000),
        );
        trace.record("synthetic", json!({}));
        assert!(trace.path.is_file());
        assert!(
            trace
                .path
                .with_extension("previous.log")
                .file_name()
                .unwrap()
                .to_string_lossy()
                .len()
                <= 255
        );
    }

    #[test]
    fn appends_per_track_and_restores_nested_worker_context() {
        let dir = tempfile::tempdir().unwrap();
        let first = SearchTrace::at(dir.path(), "Song", "Artist", Some(180_000));
        let second = SearchTrace::at(dir.path(), "Other", "Artist", Some(180_000));
        scoped(Some(&first), || {
            event("first", || json!({}));
            scoped(Some(&second), || event("other", || json!({})));
            event("retry", || json!({}));
        });
        event("outside", || json!({}));
        let rows = fs::read_to_string(&first.path).unwrap();
        let rows: Vec<Value> = rows
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["stage"], "first");
        assert_eq!(rows[1]["stage"], "retry");
        assert_eq!(fs::read_to_string(&second.path).unwrap().lines().count(), 1);
    }

    #[test]
    fn distinguishes_identity_and_duration_rejections() {
        let track = ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "abcdefghijk".into(),
            title: "Song".into(),
            channel: Some("Artist".into()),
            artists: Vec::new(),
            duration_ms: Some(194_000),
        };
        let result = match_fields(&track, 180_000, true, None, false);
        assert_eq!(result["reason"], "duration_mismatch");
        assert_eq!(result["difference_ms"], 14_000);
        assert_eq!(
            match_fields(&track, 180_000, false, None, false)["reason"],
            "identity_and_duration_mismatch"
        );
    }
}
