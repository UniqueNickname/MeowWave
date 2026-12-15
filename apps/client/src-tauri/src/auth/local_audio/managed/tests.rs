use super::*;

#[test]
fn managed_path_uses_only_supported_extensions() {
    let directory = tempfile::tempdir().unwrap();
    for extension in ["m4a", "mp3", "flac", "wav", "aac", "ogg", "opus"] {
        let relative = format!("Artist/Album/Track.{extension}");
        let path = asset_path(directory.path(), extension, &relative).unwrap();
        assert_eq!(
            path,
            directory
                .path()
                .join("Artist")
                .join("Album")
                .join(format!("Track.{extension}"))
        );
    }
    assert!(asset_path(directory.path(), "../mp3", "Artist/Album/Track.mp3").is_err());
    assert!(asset_path(directory.path(), "mp3", "flat.mp3").is_err());
}

#[test]
fn hashes_audio_larger_than_the_old_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("track.flac");
    let size = 41 * 1024 * 1024;
    File::create(&path).unwrap().set_len(size).unwrap();
    assert_eq!(digest(&path).unwrap().0, size as i64);
}

#[test]
fn detects_changed_and_empty_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("track.m4a");
    fs::write(&path, b"first").unwrap();
    let first = digest(&path).unwrap();
    fs::write(&path, b"other").unwrap();
    assert_ne!(digest(&path).unwrap(), first);
    fs::write(&path, b"").unwrap();
    assert!(digest(&path).is_err());
}
