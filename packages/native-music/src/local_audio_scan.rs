//! Read-only, streaming inventory of explicitly selected local audio.
//! Paths stay in the native process. A result is not a catalog match.
mod guard;
mod import_copy;
pub use import_copy::copy as copy_for_import;
mod tags;

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const MAX_SELECTION: usize = 256;
const MAX_DEPTH: usize = 64;
const MAX_ENTRIES: usize = 100_000;
const MAX_RESULTS: usize = 25_000;
const MAX_AUDIO_SIZE: u64 = 512 * 1024 * 1024;
const MAX_SIDECAR: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Issue {
    Missing,
    Unreadable,
    UnsafePath,
    TooLarge,
    Unsupported,
    InvalidAudio,
    MissingTags,
    Duplicate,
    Changed,
    InvalidSidecar,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScanEnd {
    Completed,
    Canceled,
    LimitReached,
    Unavailable,
}

#[derive(Debug, Default, Serialize)]
pub struct Tags {
    pub title: Option<String>,
    pub album: Option<String>,
    pub artists: Vec<String>,
    pub album_artists: Vec<String>,
    pub composers: Vec<String>,
    #[serde(skip)]
    pub year: Option<u16>,
    pub disc: Option<u32>,
    pub track: Option<u32>,
    pub duration_ms: Option<u64>,
    pub mbid: Option<String>,
    pub isrc: Option<String>,
    pub cover: Option<Fingerprint>,
}

#[derive(Debug, Serialize)]
pub struct Fingerprint {
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize)]
pub struct Sidecar {
    pub format: &'static str,
    pub fingerprint: Fingerprint,
}

#[derive(Debug, Serialize)]
pub struct ScanRow {
    pub name: String,
    pub file: Option<Fingerprint>,
    pub modified_ms: Option<u64>,
    pub tags: Option<Tags>,
    pub sidecars: Vec<Sidecar>,
    pub issues: Vec<Issue>,
}

impl ScanRow {
    fn new(path: &Path) -> Self {
        Self {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().chars().take(300).collect())
                .unwrap_or_default(),
            file: None,
            modified_ms: None,
            tags: None,
            sidecars: Vec::new(),
            issues: Vec::new(),
        }
    }
}

/// Read bounded placement metadata from a file already opened and verified by
/// the owning native process; do not scan a directory or decode cover art.
pub fn read_layout_tags(file: impl Read + Seek) -> Option<Tags> {
    tags::read_layout(file)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(output, "{byte:02x}");
    }
    output
}

fn digest(file: &mut File, size: u64, canceled: &impl Fn() -> bool) -> io::Result<[u8; 32]> {
    file.seek(SeekFrom::Start(0))?;
    let mut remaining = size;
    let mut data = [0u8; 64 * 1024];
    let mut hasher = Sha256::new();
    while remaining != 0 {
        if canceled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = remaining.min(data.len() as u64) as usize;
        file.read_exact(&mut data[..n])?;
        hasher.update(&data[..n]);
        remaining -= n as u64;
    }
    Ok(hasher.finalize().into())
}

fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mp3" | "flac" | "m4a" | "mp4" | "aac" | "ogg" | "opus" | "oga" | "wav"
            )
        })
}

fn sidecars(path: &Path, root: &Path, row: &mut ScanRow) {
    for format in ["lrc", "txt"] {
        let sidecar = path.with_extension(format);
        if matches!(fs::symlink_metadata(&sidecar), Err(ref e) if e.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        let valid = (|| {
            let file = guard::open(&sidecar, root).ok()?;
            let mut bytes = Vec::new();
            file.take(MAX_SIDECAR + 1).read_to_end(&mut bytes).ok()?;
            if bytes.is_empty()
                || bytes.len() as u64 > MAX_SIDECAR
                || bytes.contains(&0)
                || std::str::from_utf8(&bytes)
                    .ok()?
                    .trim_matches(['\u{feff}', ' ', '\t', '\r', '\n'])
                    .is_empty()
            {
                return None;
            }
            Some(Sidecar {
                format,
                fingerprint: Fingerprint {
                    bytes: bytes.len() as u64,
                    sha256: hex(&Sha256::digest(&bytes)),
                },
            })
        })();
        match valid {
            Some(found) => row.sidecars.push(found),
            None if !row.issues.contains(&Issue::InvalidSidecar) => {
                row.issues.push(Issue::InvalidSidecar)
            }
            None => {}
        }
    }
}

fn read_row(
    path: &Path,
    root: &Path,
    seen: &mut HashSet<[u8; 32]>,
    canceled: &impl Fn() -> bool,
) -> ScanRow {
    let mut row = ScanRow::new(path);
    let result = (|| {
        let mut file = guard::open(path, root)?;
        let metadata = file.metadata().map_err(|_| Issue::Unreadable)?;
        if metadata.len() == 0 {
            return Err(Issue::InvalidAudio);
        }
        if metadata.len() > MAX_AUDIO_SIZE {
            return Err(Issue::TooLarge);
        }
        let tags = tags::read(&mut file, canceled);
        let key = digest(&mut file, metadata.len(), canceled).map_err(|_| Issue::Unreadable)?;
        let after = file.metadata().map_err(|_| Issue::Unreadable)?;
        if after.len() != metadata.len() || after.modified().ok() != metadata.modified().ok() {
            return Err(Issue::Changed);
        }
        row.modified_ms = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| u64::try_from(d.as_millis()).ok());
        row.file = Some(Fingerprint {
            bytes: metadata.len(),
            sha256: hex(&key),
        });
        if !seen.insert(key) {
            row.issues.push(Issue::Duplicate);
        }
        let tags = tags.ok_or(Issue::InvalidAudio)?;
        if tags.title.is_none() || tags.artists.is_empty() {
            row.issues.push(Issue::MissingTags);
        }
        row.tags = Some(tags);
        sidecars(path, root, &mut row);
        Ok(())
    })();
    if let Err(issue) = result {
        row.issues.push(issue);
    }
    row
}

fn emit(
    path: &Path,
    root: Option<&Path>,
    row: ScanRow,
    results: &mut usize,
    output: &mut impl FnMut(&Path, Option<&Path>, ScanRow) -> bool,
) -> Result<(), ScanEnd> {
    if *results >= MAX_RESULTS {
        return Err(ScanEnd::LimitReached);
    }
    *results += 1;
    if output(path, root, row) {
        Ok(())
    } else {
        Err(ScanEnd::Unavailable)
    }
}

fn error_row(path: &Path, issue: Issue) -> ScanRow {
    let mut row = ScanRow::new(path);
    row.issues.push(issue);
    row
}

fn walk(
    root: &Path,
    initial: PathBuf,
    canceled: &impl Fn() -> bool,
    visit: &mut impl FnMut(&Path, Option<Issue>) -> Result<(), ScanEnd>,
    entries: &mut usize,
) -> Result<(), ScanEnd> {
    let mut stack: Vec<guard::Directory> = Vec::new();
    let mut next = Some(initial);
    while let Some(path) = next.take().or_else(|| loop {
        match stack.last_mut()?.entries.next() {
            Some(Ok(entry)) => break Some(entry.path()),
            Some(Err(_)) => {
                *entries += 1;
                if *entries >= MAX_ENTRIES {
                    break Some(root.to_owned());
                }
            }
            None => {
                stack.pop();
            }
        }
    }) {
        *entries += 1;
        if *entries > MAX_ENTRIES {
            return Err(ScanEnd::LimitReached);
        }
        if canceled() {
            return Err(ScanEnd::Canceled);
        }
        match guard::check(&path) {
            Ok(metadata) if metadata.is_dir() => {
                if stack.len() >= MAX_DEPTH {
                    return Err(ScanEnd::LimitReached);
                }
                if guard::inside(&path, root).is_err() {
                    visit(&path, Some(Issue::UnsafePath))?;
                    continue;
                }
                match guard::directory(&path, root) {
                    Ok(directory) => stack.push(directory),
                    Err(issue) => visit(&path, Some(issue))?,
                }
            }
            Ok(metadata) if metadata.is_file() && supported(&path) => visit(&path, None)?,
            Ok(_) => {}
            Err(issue) => visit(&path, Some(issue))?,
        }
    }
    Ok(())
}

pub fn scan(
    selected: &[PathBuf],
    canceled: impl Fn() -> bool,
    mut output: impl FnMut(ScanRow) -> bool,
) -> ScanEnd {
    scan_with_paths(selected, canceled, |_, _, row| output(row))
}

/// Native consumers may retain the selected path and canonical selection root.
/// Neither is part of the serializable scan row. Failed rows can lack a root.
pub fn scan_with_paths(
    selected: &[PathBuf],
    canceled: impl Fn() -> bool,
    mut output: impl FnMut(&Path, Option<&Path>, ScanRow) -> bool,
) -> ScanEnd {
    if selected.len() > MAX_SELECTION {
        return ScanEnd::LimitReached;
    }
    let mut seen = HashSet::new();
    let (mut entries, mut results) = (0, 0);
    let mut run = || {
        for path in selected {
            if canceled() {
                return Err(ScanEnd::Canceled);
            }
            let metadata = match guard::check(path) {
                Ok(value) => value,
                Err(issue) => {
                    emit(
                        path,
                        None,
                        error_row(path, issue),
                        &mut results,
                        &mut output,
                    )?;
                    continue;
                }
            };
            if metadata.is_file() && !supported(path) {
                emit(
                    path,
                    None,
                    error_row(path, Issue::Unsupported),
                    &mut results,
                    &mut output,
                )?;
                continue;
            }
            let root = if metadata.is_dir() {
                Some(path.as_path())
            } else {
                path.parent()
            };
            let Some(root) = root.and_then(|p| fs::canonicalize(p).ok()) else {
                emit(
                    path,
                    None,
                    error_row(path, Issue::Unreadable),
                    &mut results,
                    &mut output,
                )?;
                continue;
            };
            let mut visit = |candidate: &Path, error| {
                let row = match error {
                    Some(issue) => error_row(candidate, issue),
                    None => read_row(candidate, &root, &mut seen, &canceled),
                };
                if canceled() {
                    return Err(ScanEnd::Canceled);
                }
                emit(candidate, Some(&root), row, &mut results, &mut output)
            };
            walk(&root, path.clone(), &canceled, &mut visit, &mut entries)?;
        }
        Ok(())
    };
    run().map_or_else(|end| end, |_| ScanEnd::Completed)
}

#[cfg(test)]
mod tests;
