//! Reuse release-scoped local images before attempting any external request.
use std::{
    fs,
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::{hex_digest, legacy, open_locked, open_verified, LocalAudioProfile, Payload};
use crate::{
    auth::AuthClient,
    library::{
        catalog::artwork::files, local_audio::artwork, local_profile::ProfileScope,
        profile_db::open_database,
    },
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const LIMIT: usize = 8 * 1024 * 1024;

fn payload(bytes: Vec<u8>) -> Option<Payload> {
    files::mime(&bytes)?;
    if bytes.is_empty() || bytes.len() > LIMIT {
        return None;
    }
    Some(Payload {
        digest: hex_digest(&Sha256::digest(&bytes))?,
        size: i64::try_from(bytes.len()).ok()?,
        body: bytes.into(),
        duration_ms: 0,
        origin_header: None,
        declared_origin_header: None,
        local_file: false,
    })
}

// ffmpeg is optional on the client. Never fetch it or access a remote input.
// Only attached pictures are selected; ordinary video frames are not covers.
fn embedded(path: &Path) -> Option<Vec<u8>> {
    let directory = tempfile::tempdir().ok()?;
    let image = directory.path().join("cover.bin");
    let mut child = Command::new("ffmpeg")
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "mov,mp3,flac,wav,aac,ogg",
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            "0:v:disp:attached_pic",
            "-frames:v",
            "1",
            "-c:v",
            "copy",
            "-fs",
            "8388608",
            "-f",
            "image2",
            "-update",
            "1",
        ])
        .arg(&image)
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if start.elapsed() < Duration::from_secs(8) => {
                thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let file = fs::File::open(image).ok()?;
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= LIMIT && files::mime(&bytes).is_some()).then_some(bytes)
}

pub(super) async fn prepare(
    state: &AuthClient,
    profile: &Path,
    device: Uuid,
    recording: Uuid,
    release: Uuid,
) -> Option<Payload> {
    let scope = ProfileScope {
        path: profile.to_owned(),
        device,
    };
    let key = format!("releases/{release}");
    if let Some(copy) = artwork::read(state, &scope, &key).await.and_then(payload) {
        return Some(copy);
    }
    // A cached provider URL is eligible only when associated with this exact
    // release in the local catalog. Do not fetch any URL in this routine.
    let mut database = open_database(profile).await.ok()?;
    let urls: Vec<String> = sqlx::query_scalar(
        "SELECT json_extract(payload,'$.release.artwork_url') FROM cached_entities
         WHERE kind='release' AND entity_id=? AND json_type(payload,'$.release.artwork_url')='text'
         UNION SELECT json_extract(payload,'$.release.artwork') FROM cached_entities
         WHERE kind='release' AND entity_id=? AND json_type(payload,'$.release.artwork')='text'",
    )
    .bind(release.to_string())
    .bind(release.to_string())
    .fetch_all(&mut database)
    .await
    .unwrap_or_default();
    let mut keys = urls;
    keys.push(key);
    // A provider hint belongs to the requested album only if its cached
    // release title matches. This also recovers the old display_cover cache.
    let observed: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT DISTINCT json_extract(o.display_metadata,'$.artwork_url'),o.display_cover
         FROM provider_observations o JOIN cached_entities r ON r.kind='release' AND r.entity_id=?1
         JOIN json_each(r.payload,'$.tracks') t ON json_extract(t.value,'$.recording_id')=o.recording_id
         WHERE o.device_id=?2 AND json_extract(o.display_metadata,'$.album')=json_extract(r.payload,'$.release.title')
           AND json_type(o.display_metadata,'$.artwork_url')='text' LIMIT 32",
    )
    .bind(release.to_string())
    .bind(device.to_string())
    .fetch_all(&mut database)
    .await
    .unwrap_or_default();
    keys.extend(observed.iter().map(|(url, _)| url.clone()));
    keys.sort();
    keys.dedup();
    for key in &keys {
        if let Some(copy) = artwork::read(state, &scope, key).await.and_then(payload) {
            return Some(copy);
        }
    }
    let cache_path = profile.to_owned();
    let cache_keys = keys.clone();
    if let Some(copy) = tokio::task::spawn_blocking(move || {
        cache_keys
            .iter()
            .find_map(|key| files::cache_read(&cache_path, key).and_then(payload))
    })
    .await
    .ok()
    .flatten()
    {
        return Some(copy);
    }
    for key in keys {
        let bytes: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT bytes FROM local_artwork_cache WHERE cache_key=? AND length(bytes)<=8388608",
        )
        .bind(key)
        .fetch_optional(&mut database)
        .await
        .ok()
        .flatten();
        if let Some(copy) = bytes.and_then(payload) {
            return Some(copy);
        }
    }
    if let Some(copy) = observed
        .iter()
        .filter_map(|(_, data)| data.as_deref())
        .find_map(|data| files::decode(data).and_then(payload))
    {
        return Some(copy);
    }
    drop(database);
    let mut local = LocalAudioProfile::open(state, Some(profile)).await.ok()?;
    if local.device != device {
        return None;
    }
    let managed = local.verified_managed_for_playback(recording).await.ok()?;
    let linked = local.linked_for_storage(recording).await.ok()?;
    drop(local);
    tokio::task::spawn_blocking(move || {
        let managed = managed.and_then(|(asset, path)| {
            let lease = open_verified(&path, u64::try_from(asset.size_bytes).ok()?, &asset.sha256)?;
            let result = embedded(&path);
            drop(lease);
            result.and_then(payload)
        });
        managed.or_else(|| {
            linked
                .iter()
                .filter_map(|bytes| legacy::safe_path(bytes))
                .find_map(|path: PathBuf| {
                    let lease = open_locked(&path)?;
                    let result = embedded(&path);
                    drop(lease);
                    result.and_then(payload)
                })
        })
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_raster_or_oversized_local_artwork() {
        assert!(payload(b"<svg/>".to_vec()).is_none());
        let mut bytes = vec![0xff, 0xd8, 0xff];
        bytes.resize(LIMIT + 1, 0);
        assert!(payload(bytes).is_none());
        let image = payload(vec![0xff, 0xd8, 0xff, 1]).unwrap();
        assert_eq!(image.duration_ms, 0);
        assert_eq!(image.size, 4);
    }
}
