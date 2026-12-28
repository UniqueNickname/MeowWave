//! Human-readable managed paths, separate from the stable asset identity.
use std::{
    fs,
    io::Write,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

use meowwave_native_music::media_layout::{cover_filename, LayoutPolicy, Placement};
use uuid::Uuid;

use crate::audio::AudioError;

mod metadata;
pub(crate) use metadata::Metadata;

const ERROR: AudioError = AudioError::AudioLinkStorageUnavailable;

const POLICY: LayoutPolicy = LayoutPolicy::Client;

pub(super) fn relative_path(
    directory: &Path,
    metadata: &Metadata,
    title: &str,
    extension: &str,
    collision: Option<Uuid>,
) -> String {
    let year = metadata.year.map(|year| format!("{year:04}"));
    let collision = collision.map(|id| id.to_string());
    let placement = Placement {
        policy: POLICY,
        artist: &metadata.artist,
        album: &metadata.album,
        year: year.as_deref(),
        disc: metadata.disc,
        track: metadata.track,
    };
    // WinRT and the final no-clobber rename need a path shorter than MAX_PATH,
    // including the profile root, track number, collision UUID and extension.
    let mut stem = POLICY.component(title, "Untitled");
    let prefix = directory.as_os_str().encode_wide().count() + 1;
    loop {
        let path = placement.track_path(&stem, "Untitled", extension, collision.as_deref());
        if prefix + path.encode_utf16().count() < 260 || stem.chars().count() <= 1 {
            return path;
        }
        stem.pop();
    }
}

pub(super) fn resolve(
    directory: &Path,
    relative: &str,
    extension: &str,
) -> Result<PathBuf, AudioError> {
    let parts: Vec<_> = relative.split('/').collect();
    if parts.len() != 3
        || !parts.iter().all(|part| POLICY.valid_component(part))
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
pub(crate) fn check_parents(directory: &Path) -> Result<(), AudioError> {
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

pub(crate) fn ensure_directory(directory: &Path) -> Result<(), AudioError> {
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
    let path = directory.join(cover_filename("webp"));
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
        let relative = relative_path(Path::new(r"C:\music"), &metadata, "うろん", "m4a", None);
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
        let collision = relative_path(
            Path::new(r"C:\music"),
            &metadata,
            "うろん",
            "m4a",
            Some(Uuid::new_v4()),
        );
        assert_ne!(relative, collision);
    }

    #[test]
    fn long_profile_and_album_preserve_track_number_extension_and_collision_id() {
        let root = PathBuf::from("a".repeat(109));
        let metadata = Metadata {
            artist: "Artist name".into(),
            album: "b".repeat(64),
            track: Some(11),
            ..Metadata::default()
        };
        let id = Uuid::new_v4();
        for collision in [None, Some(id)] {
            let path = relative_path(&root, &metadata, &"🎵".repeat(40), "flac", collision);
            assert!(path.contains("/1-11 - "));
            assert_eq!(path.contains(&id.to_string()), collision.is_some());
            assert!(
                resolve(&root, &path, "flac")
                    .unwrap()
                    .as_os_str()
                    .encode_wide()
                    .count()
                    < 260
            );
        }
    }

    #[test]
    fn untrusted_paths_are_rejected() {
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
