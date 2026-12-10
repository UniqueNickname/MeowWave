//! Human-readable managed paths, separate from the stable asset identity.
use std::{
    fs,
    io::Write,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

use uuid::Uuid;

use crate::audio::AudioError;

mod metadata;
pub(crate) use metadata::Metadata;

const ERROR: AudioError = AudioError::AudioLinkStorageUnavailable;

fn forbidden(c: char) -> bool {
    c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
}

fn reserved(value: &str) -> bool {
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn component(value: &str, fallback: &str) -> String {
    let mut result = String::new();
    let mut units = 0;
    for c in value.trim().chars() {
        let c = if forbidden(c) { '_' } else { c };
        units += c.len_utf16();
        if units > 64 {
            break;
        }
        result.push(c);
    }
    let result = result.trim_matches([' ', '.']);
    if result.is_empty() {
        fallback.to_owned()
    } else if reserved(result) {
        format!("_{result}")
    } else {
        result.to_owned()
    }
}

fn valid_component(value: &str) -> bool {
    !value.is_empty()
        && !value.ends_with([' ', '.'])
        && !value.chars().any(forbidden)
        && !reserved(value)
        && value.encode_utf16().count() <= 160
}

pub(super) fn relative_path(
    metadata: &Metadata,
    title: &str,
    extension: &str,
    collision: Option<Uuid>,
) -> String {
    let artist = component(&metadata.artist, "Unknown artist");
    let album = component(&metadata.album, "Unknown album");
    let album = match metadata.year {
        Some(year) => format!("{year:04} - {album}"),
        None => album,
    };
    let title = component(title, "Untitled");
    let track = match metadata.track {
        Some(track) => format!("{}-{track:02} - {title}", metadata.disc.unwrap_or(1)),
        None => title,
    };
    let track = match collision {
        Some(id) => format!("{track} [{id}]"),
        None => track,
    };
    format!("{artist}/{album}/{track}.{extension}")
}

pub(super) fn resolve(
    directory: &Path,
    relative: &str,
    extension: &str,
) -> Result<PathBuf, AudioError> {
    let parts: Vec<_> = relative.split('/').collect();
    if parts.len() != 3
        || !parts.iter().all(|part| valid_component(part))
        || Path::new(parts[2]).extension().and_then(|ext| ext.to_str()) != Some(extension)
    {
        return Err(ERROR);
    }
    Ok(directory.join(parts[0]).join(parts[1]).join(parts[2]))
}

fn safe_directory(metadata: &fs::Metadata) -> bool {
    metadata.is_dir() && metadata.file_attributes() & 0x400 == 0
}

// Reject junctions and symlinks at every existing ancestor, including the
// selected root. Missing directories are permitted until a managed write.
pub(super) fn check_parents(directory: &Path) -> Result<(), AudioError> {
    for parent in directory.ancestors() {
        if parent.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(parent) {
            Ok(metadata) if safe_directory(&metadata) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(ERROR),
        }
    }
    Ok(())
}

pub(super) fn ensure_directory(directory: &Path) -> Result<(), AudioError> {
    check_parents(directory)?;
    if let Some(parent) = directory
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        if !parent.exists() {
            ensure_directory(parent)?;
        }
    }
    match fs::create_dir(directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(ERROR),
    }
    if !fs::symlink_metadata(directory).is_ok_and(|metadata| safe_directory(&metadata)) {
        return Err(ERROR);
    }
    Ok(())
}

pub(super) fn occupied(path: &Path) -> Result<bool, AudioError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(ERROR),
    }
}

pub(super) fn write_cover(audio: &Path, cover: Option<&[u8]>) -> Result<(), AudioError> {
    let Some(bytes) = cover else {
        return Ok(());
    };
    let directory = audio.parent().ok_or(ERROR)?;
    check_parents(directory)?;
    let path = directory.join("cover.webp");
    if occupied(&path)? {
        return Ok(());
    }
    let mut part = tempfile::Builder::new()
        .suffix(".part")
        .tempfile_in(directory)
        .map_err(|_| ERROR)?;
    part.write_all(bytes)
        .and_then(|_| part.as_file().sync_all())
        .map_err(|_| ERROR)?;
    part.persist_noclobber(path).map_err(|_| ERROR)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_keeps_unicode_and_track_order() {
        let metadata = Metadata {
            artist: "AHUB".into(),
            album: "うろん".into(),
            year: Some(2025),
            disc: Some(1),
            track: Some(1),
            ..Metadata::default()
        };
        let relative = relative_path(&metadata, "うろん", "m4a", None);
        assert_eq!(relative, "AHUB/2025 - うろん/1-01 - うろん.m4a");
        let directory = tempfile::tempdir().unwrap();
        let path = resolve(directory.path(), &relative, "m4a").unwrap();
        assert_eq!(
            path,
            directory
                .path()
                .join("AHUB")
                .join("2025 - うろん")
                .join("1-01 - うろん.m4a")
        );
        let collision = relative_path(&metadata, "うろん", "m4a", Some(Uuid::new_v4()));
        assert_ne!(relative, collision);
    }

    #[test]
    fn unsafe_windows_names_are_sanitized_and_untrusted_paths_rejected() {
        assert_eq!(component("CON.txt", "fallback"), "_CON.txt");
        assert_eq!(component("..", "fallback"), "fallback");
        assert_eq!(component("A/B:C", "fallback"), "A_B_C");
        assert_eq!(component(&"猫".repeat(100), "fallback").chars().count(), 64);
        let root = Path::new(r"C:\music");
        for relative in [
            "../Album/Track.mp3",
            "Artist/../Track.mp3",
            "Artist/Album/..",
            "Artist/Album/C:Track.mp3",
            "Artist/Album/CON.mp3",
            "Artist/Album/Track.mp3 ",
            "Artist/Album/Track.wav",
            "Artist\\Other/Album/Track.mp3",
            "/Artist/Album/Track.mp3",
        ] {
            assert!(resolve(root, relative, "mp3").is_err(), "{relative}");
        }
    }

    #[test]
    fn cover_never_overwrites_an_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let audio = directory.path().join("track.m4a");
        let cover = directory.path().join("cover.webp");
        write_cover(&audio, Some(b"first")).unwrap();
        write_cover(&audio, Some(b"second")).unwrap();
        assert_eq!(fs::read(cover).unwrap(), b"first");
    }
}
