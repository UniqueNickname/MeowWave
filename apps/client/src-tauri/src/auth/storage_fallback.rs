//! Background, native-only upload of verified managed audio to a paired node.
use std::{
    fmt::Write as _,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::atomic::Ordering,
    time::Duration,
};

use reqwest::{header, Client, StatusCode, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};
use zeroize::Zeroizing;

use super::{
    api::server_url, local_audio::LocalAudioProfile, sync_snapshot::profile_path, AuthClient,
};

#[derive(Deserialize)]
struct Reply {
    grant: Option<Grant>,
}

#[derive(Deserialize)]
struct Grant {
    job_id: String,
    recording_id: Uuid,
    endpoint: String,
    ticket: String,
}

fn upload_url(endpoint: &str) -> Option<Url> {
    let origin = server_url(endpoint).ok()?;
    if origin.path() != "/" {
        return None;
    }
    origin.join("v1/objects/audio/fallback").ok()
}

fn hex_digest(bytes: &[u8]) -> Option<String> {
    if bytes.len() != 32 {
        return None;
    }
    let mut digest = String::with_capacity(64);
    for byte in bytes {
        write!(&mut digest, "{byte:02x}").ok()?;
    }
    Some(digest)
}

// Validate the exact handle used for upload. Deny concurrent writers and
// replacement of the file until the request body has been consumed.
fn open_verified(path: &Path, size: u64, digest: &[u8]) -> Option<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() != size
    {
        return None;
    }
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).ok()?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    if &hash.finalize()[..] != digest {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    Some(file)
}

async fn send(http: &Client, grant: Grant, file: File, size: i64, digest: &str) -> Option<()> {
    let endpoint = upload_url(&grant.endpoint)?;
    let ticket = Zeroizing::new(grant.ticket);
    if ticket.is_empty() || ticket.len() > 4096 || size <= 0 {
        return None;
    }
    let file = tokio::fs::File::from_std(file);
    let response = http
        .put(endpoint)
        .bearer_auth(ticket.as_str())
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, size)
        .header("x-meowwave-sha256", digest)
        .body(file)
        .send()
        .await
        .ok()?;
    (response.status() == StatusCode::NO_CONTENT).then_some(())
}

pub(crate) async fn step(state: &AuthClient, cursor: &mut String) -> Option<()> {
    if state.network_reauth_required.load(Ordering::Relaxed) {
        return None;
    }
    let (grant, profile, device) = {
        let mut current = state.session.lock().await;
        let session = current
            .as_mut()
            .filter(|session| session.can_read_offline())?;
        let profile = profile_path(&state.data_root, &session.origin, session.user.id);
        let reply: Reply = session
            .request_json(state, "v1/storage/fallback/next", 8192, |url| {
                state
                    .http
                    .post(url)
                    .json(&serde_json::json!({"after_job":cursor.as_str()}))
            })
            .await
            .ok()?;
        let Some(grant) = reply.grant else {
            cursor.clear();
            return None;
        };
        (grant, profile, session.device)
    };
    // Rotate across jobs, including missing files, so an unavailable local
    // candidate cannot block other recordings or another device.
    cursor.clone_from(&grant.job_id);
    let (asset, path) = {
        let mut local = LocalAudioProfile::open(state, Some(&profile)).await.ok()?;
        if local.device != device {
            return None;
        }
        local
            .verified_managed_for_playback(grant.recording_id)
            .await
            .ok()??
    };
    let digest = hex_digest(&asset.sha256)?;
    let size = u64::try_from(asset.size_bytes).ok()?;
    let file = tokio::task::spawn_blocking(move || open_verified(&path, size, &asset.sha256))
        .await
        .ok()??;
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(310))
        .build()
        .ok()?;
    send(&http, grant, file, size as i64, &digest).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_handle_rejects_replaced_or_truncated_audio() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("audio.mp3");
        std::fs::write(&path, b"abc").unwrap();
        let digest = Sha256::digest(b"abc");
        let file = open_verified(&path, 3, &digest).unwrap();
        assert!(std::fs::write(&path, b"xyz").is_err());
        drop(file);
        std::fs::write(&path, b"xyz").unwrap();
        assert!(open_verified(&path, 3, &digest).is_none());
        assert!(open_verified(&path, 2, &digest).is_none());
    }

    #[test]
    fn uploads_use_only_paired_origin_and_fixed_path() {
        assert_eq!(
            upload_url("https://storage.example").unwrap().as_str(),
            "https://storage.example/v1/objects/audio/fallback"
        );
        assert!(upload_url("http://127.0.0.1:8788").is_some());
        assert!(upload_url("http://storage.example").is_none());
        assert!(upload_url("https://storage.example/path").is_none());
        assert!(upload_url("https://user:secret@storage.example").is_none());
        assert!(hex_digest(&[0; 31]).is_none());
        assert_eq!(hex_digest(&[0xab; 32]).unwrap(), "ab".repeat(32));
    }
}
