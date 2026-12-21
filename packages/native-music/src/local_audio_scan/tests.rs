use super::*;

fn wav(path: &Path) {
    let mut data = Vec::new();
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&8036u32.to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes()); // PCM
    data.extend_from_slice(&1u16.to_le_bytes()); // mono
    data.extend_from_slice(&8000u32.to_le_bytes());
    data.extend_from_slice(&8000u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&8u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&8000u32.to_le_bytes());
    data.resize(8044, 128);
    fs::write(path, data).unwrap();
}

#[test]
fn reads_nested_unicode_and_lyrics_without_exposing_paths_or_changing_files() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("曲");
    fs::create_dir(&nested).unwrap();
    let first = nested.join("Море.wav");
    wav(&first);
    let before = fs::read(&first).unwrap();
    fs::copy(&first, nested.join("Dupe.WAV")).unwrap();
    fs::write(first.with_extension("lrc"), "[00:01.00]Текст").unwrap();
    fs::write(first.with_extension("txt"), [0xff]).unwrap();
    let mut rows = Vec::new();
    let result = scan(
        &[dir.path().to_owned()],
        || false,
        |row| {
            rows.push(row);
            true
        },
    );
    assert_eq!(result, ScanEnd::Completed);
    assert_eq!(rows.len(), 2);
    let primary = rows.iter().find(|row| row.name == "Море.wav").unwrap();
    assert_eq!(primary.tags.as_ref().unwrap().duration_ms, Some(1000));
    assert_eq!(primary.sidecars[0].format, "lrc");
    assert!(primary.issues.contains(&Issue::InvalidSidecar));
    assert_eq!(
        rows.iter()
            .filter(|r| r.issues.contains(&Issue::Duplicate))
            .count(),
        1
    );
    assert_eq!(
        rows[0].file.as_ref().unwrap().sha256,
        rows[1].file.as_ref().unwrap().sha256
    );
    let json = serde_json::to_string(&rows).unwrap();
    assert!(!json.contains("Текст") && !json.contains("曲"));
    assert_eq!(fs::read(first).unwrap(), before);
}

#[test]
fn cancellation_and_errors_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let bogus = dir.path().join("missing.wav");
    let large = dir.path().join("large.flac");
    File::create(&large)
        .unwrap()
        .set_len(MAX_AUDIO_SIZE + 1)
        .unwrap();
    let bad = dir.path().join("bad.mp3");
    fs::write(&bad, [0u8; 10]).unwrap();
    let mut issues = Vec::new();
    assert_eq!(
        scan(
            &[bogus, large, bad],
            || false,
            |r| {
                issues.extend(r.issues);
                true
            }
        ),
        ScanEnd::Completed
    );
    assert_eq!(
        issues,
        [Issue::Missing, Issue::TooLarge, Issue::InvalidAudio]
    );
    assert_eq!(
        scan(&[dir.path().to_owned()], || true, |_| unreachable!()),
        ScanEnd::Canceled
    );
}

#[cfg(unix)]
#[test]
fn does_not_follow_directory_or_file_links() {
    use std::os::unix::fs::symlink;
    let selected = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("hidden.wav");
    wav(&target);
    symlink(outside.path(), selected.path().join("outside")).unwrap();
    symlink(target, selected.path().join("link.wav")).unwrap();
    let mut rows = Vec::new();
    assert_eq!(
        scan(
            &[selected.path().into()],
            || false,
            |row| {
                rows.push(row);
                true
            }
        ),
        ScanEnd::Completed
    );
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .all(|r| r.file.is_none() && r.issues == [Issue::UnsafePath]));
}

#[cfg(windows)]
#[test]
fn does_not_follow_windows_junctions() {
    let selected = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    wav(&outside.path().join("hidden.wav"));
    let junction = selected.path().join("link");
    assert!(std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(outside.path())
        .status()
        .unwrap()
        .success());
    let mut rows = Vec::new();
    assert_eq!(
        scan(
            &[selected.path().into()],
            || false,
            |row| {
                rows.push(row);
                true
            }
        ),
        ScanEnd::Completed
    );
    std::fs::remove_dir(junction).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].issues, [Issue::UnsafePath]);
    assert!(rows[0].file.is_none());
}

#[test]
fn preserves_ordered_tags_and_summarizes_embedded_artwork() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use lofty::{
        config::WriteOptions,
        picture::Picture,
        tag::{Accessor, ItemKey, Tag, TagExt, TagType},
    };
    let selected = tempfile::tempdir().unwrap();
    let path = selected.path().join("有名.wav");
    wav(&path);
    let bytes = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+Yy1sAAAAASUVORK5CYII=").unwrap();
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_title("曲".into());
    tag.set_album("Album".into());
    tag.set_disk(2);
    tag.set_track(9);
    tag.insert_text(ItemKey::TrackArtist, "Artist".into());
    tag.insert_text(ItemKey::AlbumArtist, "Group".into());
    tag.insert_text(ItemKey::Composer, "Composer".into());
    tag.insert_text(ItemKey::Isrc, "USABC2600001".into());
    tag.push_picture(Picture::from_reader(&mut bytes.as_slice()).unwrap());
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
    let mut rows = Vec::new();
    assert_eq!(
        scan(
            &[path],
            || false,
            |row| {
                rows.push(row);
                true
            }
        ),
        ScanEnd::Completed
    );
    let tags = rows[0].tags.as_ref().unwrap();
    assert_eq!(tags.title.as_deref(), Some("曲"));
    assert_eq!(tags.album.as_deref(), Some("Album"));
    assert_eq!(tags.artists, ["Artist"]);
    assert_eq!(tags.album_artists, ["Group"]);
    assert_eq!(tags.composers, ["Composer"]);
    assert_eq!((tags.disc, tags.track), (Some(2), Some(9)));
    assert_eq!(tags.isrc.as_deref(), Some("USABC2600001"));
    assert_eq!(tags.cover.as_ref().unwrap().bytes, bytes.len() as u64);
}
