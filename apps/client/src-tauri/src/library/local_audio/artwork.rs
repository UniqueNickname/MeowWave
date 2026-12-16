//! Resolve sidecars only through registered managed audio paths. Search results
//! alone never create folders in the user's music library.
use std::{fs, os::windows::fs::MetadataExt, path::PathBuf};

use super::{layout, managed::asset_path, LocalAudioProfile};
use crate::{
    auth::AuthClient, library::catalog::artwork::files, library::local_profile::ProfileScope,
};

#[derive(sqlx::FromRow)]
struct Target {
    extension: String,
    relative_path: String,
    size_bytes: i64,
    stem: String,
}

async fn targets(profile: &mut LocalAudioProfile<'_>, key: &str) -> Vec<Target> {
    // Start from matching URLs, not all recordings in the user's library.
    let query = "WITH RECURSIVE linked(id, stem) AS (
        SELECT recording_id,'cover' FROM provider_observations
        WHERE device_id=?2 AND json_extract(display_metadata,'$.artwork_url')=?1
        UNION SELECT recording_id,'artist' FROM provider_observations
        WHERE device_id=?2 AND json_extract(display_metadata,'$.artist_artwork_url')=?1
        UNION SELECT substr(?1,12),'cover' WHERE ?1 LIKE 'recordings/%'
        UNION SELECT json_extract(t.value,'$.recording_id'),'cover'
        FROM cached_entities r,json_each(r.payload,'$.tracks') t
        WHERE r.kind='release' AND r.entity_id=substr(?1,10) AND ?1 LIKE 'releases/%'
        UNION SELECT json_extract(r.payload,'$.recording_id'),l.stem
        FROM linked l JOIN cached_entities r ON r.kind='recording_redirect' AND r.entity_id=l.id
        UNION SELECT r.entity_id,l.stem
        FROM linked l JOIN cached_entities r ON r.kind='recording_redirect'
          AND json_extract(r.payload,'$.recording_id')=l.id
      )
      SELECT DISTINCT m.extension,m.relative_path,m.size_bytes,l.stem
      FROM linked l JOIN managed_audio m ON m.recording_id=l.id";
    sqlx::query_as(query)
        .bind(key)
        .bind(profile.device.to_string())
        .fetch_all(&mut profile.database)
        .await
        .unwrap_or_default()
}

fn resolve_target(root: &std::path::Path, target: Target, key: &str) -> Option<(PathBuf, String)> {
    let path = asset_path(root, &target.extension, &target.relative_path).ok()?;
    if !fs::symlink_metadata(&path).is_ok_and(|metadata| {
        metadata.is_file()
            && metadata.file_attributes() & 0x400 == 0
            && metadata.len() == target.size_bytes as u64
    }) {
        return None;
    }
    let album = path.parent()?;
    let directory = if target.stem == "artist" {
        album.parent()?
    } else {
        album
    };
    let stem = if directory.file_name()?.to_str()?.starts_with("Unknown ") {
        format!("{}-{}", target.stem, files::key_name(key))
    } else {
        target.stem
    };
    layout::check_parents(directory).ok()?;
    Some((directory.to_owned(), stem))
}

async fn directories(profile: &mut LocalAudioProfile<'_>, key: &str) -> Vec<(PathBuf, String)> {
    let Ok(root) = profile.managed_directory() else {
        return Vec::new();
    };
    let targets = targets(profile, key).await;
    targets
        .into_iter()
        .filter_map(|target| resolve_target(&root, target, key))
        .collect()
}

pub(crate) async fn read(state: &AuthClient, scope: &ProfileScope, key: &str) -> Option<Vec<u8>> {
    let mut profile = LocalAudioProfile::open(state, Some(&scope.path))
        .await
        .ok()?;
    if profile.device != scope.device {
        return None;
    }
    let directories = directories(&mut profile, key).await;
    drop(profile);
    tauri::async_runtime::spawn_blocking(move || {
        directories
            .into_iter()
            .find_map(|(directory, stem)| files::read_named(&directory, &stem))
    })
    .await
    .ok()
    .flatten()
}

pub(crate) async fn save(
    state: &AuthClient,
    scope: &ProfileScope,
    key: &str,
    bytes: &[u8],
) -> bool {
    let Ok(mut profile) = LocalAudioProfile::open(state, Some(&scope.path)).await else {
        return false;
    };
    if profile.device != scope.device {
        return false;
    }
    let directories = directories(&mut profile, key).await;
    if directories.is_empty() {
        return false;
    }
    let bytes = bytes.to_vec();
    tauri::async_runtime::spawn_blocking(move || {
        let mut saved = true;
        for (directory, stem) in directories {
            saved &= files::write_named(&directory, &stem, &bytes);
        }
        saved
    })
    .await
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_paths_follow_existing_audio_and_disambiguate_unknown_folders() {
        let root = tempfile::tempdir().unwrap();
        let artist = root.path().join("Unknown artist");
        let album = artist.join("Album");
        fs::create_dir_all(&album).unwrap();
        fs::write(album.join("song.mp3"), b"audio").unwrap();
        let target = |stem: &str| Target {
            extension: "mp3".into(),
            relative_path: "Unknown artist/Album/song.mp3".into(),
            size_bytes: 5,
            stem: stem.into(),
        };
        let (directory, stem) = resolve_target(root.path(), target("cover"), "album").unwrap();
        assert_eq!(directory, album);
        assert_eq!(stem, "cover");
        let (directory, stem) = resolve_target(root.path(), target("artist"), "artist1").unwrap();
        assert_eq!(directory, artist);
        assert_ne!(
            stem,
            resolve_target(root.path(), target("artist"), "artist2")
                .unwrap()
                .1
        );
        assert!(files::write_named(&directory, &stem, b"\xff\xd8\xffphoto"));
        assert!(files::read_named(&directory, &stem).is_some());
        fs::remove_file(album.join("song.mp3")).unwrap();
        assert!(resolve_target(root.path(), target("cover"), "album").is_none());
    }
}
