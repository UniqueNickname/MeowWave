//! Resolve sidecars only through registered managed audio paths. Search results
//! alone never create folders in the user's music library.
use std::{fs, os::windows::fs::MetadataExt, path::PathBuf};

use super::{layout, managed::asset_path, LocalAudioProfile};
use crate::auth::{
    catalog::{artwork::files, external::ProfileScope},
    AuthClient,
};

#[derive(sqlx::FromRow)]
struct Target {
    extension: String,
    relative_path: String,
    size_bytes: i64,
    stem: String,
}

async fn targets(profile: &mut LocalAudioProfile<'_>, key: &str) -> Vec<Target> {
    // The reverse redirects are the same identity chain used by display metadata.
    let query = "WITH RECURSIVE linked(asset, id) AS (
        SELECT recording_id, recording_id FROM managed_audio
        UNION SELECT l.asset, r.entity_id FROM linked l JOIN cached_entities r
        ON r.kind='recording_redirect' AND json_extract(r.payload,'$.recording_id')=l.id
      )
      SELECT DISTINCT m.extension,m.relative_path,m.size_bytes,
        CASE WHEN json_extract(o.display_metadata,'$.artist_artwork_url')=?1 THEN 'artist' ELSE 'cover' END AS stem
      FROM managed_audio m JOIN linked l ON l.asset=m.recording_id
      JOIN provider_observations o ON o.recording_id=l.id AND o.device_id=?2
      WHERE json_extract(o.display_metadata,'$.artwork_url')=?1
         OR json_extract(o.display_metadata,'$.artist_artwork_url')=?1
      UNION
      SELECT m.extension,m.relative_path,m.size_bytes,'cover' FROM managed_audio m
      WHERE 'recordings/' || m.recording_id=?1
         OR EXISTS(SELECT 1 FROM cached_entities r,json_each(r.payload,'$.tracks') t
            WHERE r.kind='release' AND 'releases/' || r.entity_id=?1
              AND json_extract(t.value,'$.recording_id')=m.recording_id)";
    sqlx::query_as(query)
        .bind(key)
        .bind(profile.device.to_string())
        .fetch_all(&mut profile.database)
        .await
        .unwrap_or_default()
}

async fn directories(
    state: &AuthClient,
    scope: &ProfileScope,
    key: &str,
) -> Vec<(PathBuf, String)> {
    let Ok(mut profile) = LocalAudioProfile::open(state, Some(&scope.path)).await else {
        return Vec::new();
    };
    if profile.device != scope.device {
        return Vec::new();
    }
    let Ok(root) = profile.managed_directory() else {
        return Vec::new();
    };
    let targets = targets(&mut profile, key).await;
    targets.into_iter().filter_map(|target| {
        let path = asset_path(&root, &target.extension, &target.relative_path).ok()?;
        if !fs::symlink_metadata(&path).is_ok_and(|metadata| {
            metadata.is_file() && metadata.file_attributes() & 0x400 == 0
                && metadata.len() == target.size_bytes as u64
        }) {
            return None;
        }
        let album = path.parent()?;
        let directory = if target.stem == "artist" { album.parent()? } else { album };
        if directory.file_name()?.to_str()?.starts_with("Unknown ") {
            return None;
        }
        layout::check_parents(directory).ok()?;
        Some((directory.to_owned(), target.stem))
    }).collect()
}

pub(crate) async fn read(state: &AuthClient, scope: &ProfileScope, key: &str) -> Option<Vec<u8>> {
    let directories = directories(state, scope, key).await;
    tauri::async_runtime::spawn_blocking(move || {
        directories.into_iter().find_map(|(directory, stem)| files::read_named(&directory, &stem))
    }).await.ok().flatten()
}

pub(crate) async fn save(
    state: &AuthClient,
    scope: &ProfileScope,
    key: &str,
    bytes: &[u8],
) -> bool {
    let directories = directories(state, scope, key).await;
    if directories.is_empty() {
        return false;
    }
    // Hold the profile lease through the short, bounded writes; never across HTTP.
    let Ok(_lease) = crate::auth::catalog::external::hold_profile_scope(state, scope).await else {
        return false;
    };
    let bytes = bytes.to_vec();
    tauri::async_runtime::spawn_blocking(move || {
        let mut saved = true;
        for (directory, stem) in directories {
            saved &= files::write_named(&directory, &stem, &bytes);
        }
        saved
    }).await.unwrap_or(false)
}
