//! Background, native-only upload of verified managed audio to a paired node.
use std::{
    fmt::Write as _,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};

use meowwave_native_music::audio_provenance::{
    declared_origin_header, AudioProvenance, Delivery, DECLARED_IMPORT_ORIGIN_HEADER,
    LOCAL_FILE_HEADER, ORIGIN_HEADER,
};
use reqwest::{header, Client, StatusCode, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};
use zeroize::Zeroizing;

mod artwork;
mod legacy;

use super::{
    api::server_url, local_audio::LocalAudioProfile, profile_db::profile_path, AuthClient,
};

#[derive(Deserialize)]
struct Reply {
    grant: Option<Grant>,
}

#[derive(Deserialize)]
struct Grant {
    job_id: String,
    recording_id: Uuid,
    release_id: Option<Uuid>,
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
fn open_locked(path: &Path) -> Option<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() == 0
    {
        return None;
    }
    Some(file)
}

fn hash_locked(file: &mut File) -> Option<Vec<u8>> {
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).ok()?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    Some(hash.finalize().to_vec())
}

fn open_verified(path: &Path, size: u64, digest: &[u8]) -> Option<File> {
    let mut file = open_locked(path)?;
    if file.metadata().ok()?.len() != size || hash_locked(&mut file)?.as_slice() != digest {
        return None;
    }
    Some(file)
}

struct LocalCopy {
    file: File,
    size: i64,
    digest: String,
    duration_ms: i64,
    origin_header: Option<String>,
    declared_origin_header: Option<String>,
    local_file: bool,
}

struct Payload {
    body: reqwest::Body,
    size: i64,
    digest: String,
    duration_ms: i64,
    origin_header: Option<String>,
    declared_origin_header: Option<String>,
    local_file: bool,
}

impl From<LocalCopy> for Payload {
    fn from(copy: LocalCopy) -> Self {
        Self {
            body: tokio::fs::File::from_std(copy.file).into(),
            size: copy.size,
            digest: copy.digest,
            duration_ms: copy.duration_ms,
            origin_header: copy.origin_header,
            declared_origin_header: copy.declared_origin_header,
            local_file: copy.local_file,
        }
    }
}

async fn send(http: &Client, grant: Grant, copy: Payload) -> Result<StatusCode, &'static str> {
    let mut endpoint = upload_url(&grant.endpoint).ok_or("invalid_endpoint")?;
    if grant.release_id.is_some() {
        endpoint.set_path("/v1/objects/artwork/fallback");
    }
    let ticket = Zeroizing::new(grant.ticket);
    if ticket.is_empty()
        || ticket.len() > 4096
        || copy.size <= 0
        || (grant.release_id.is_some() && (copy.duration_ms != 0 || copy.size > 8 * 1024 * 1024))
        || (grant.release_id.is_none() && !(1..=1_205_000).contains(&copy.duration_ms))
    {
        return Err("invalid_offer");
    }
    let request = http
        .put(endpoint)
        .bearer_auth(ticket.as_str())
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, copy.size)
        .header("x-meowwave-sha256", copy.digest)
        .header("x-meowwave-duration-ms", copy.duration_ms)
        .body(copy.body);
    let request = match copy.origin_header.filter(|_| grant.release_id.is_none()) {
        Some(origin) => request.header(ORIGIN_HEADER, origin),
        None => request,
    };
    let request = if grant.release_id.is_none() && copy.local_file {
        let request = request.header(LOCAL_FILE_HEADER, "1");
        match copy.declared_origin_header {
            Some(label) => request.header(DECLARED_IMPORT_ORIGIN_HEADER, label),
            None => request,
        }
    } else {
        request
    };
    let response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            "network_timeout"
        } else if error.is_connect() {
            "network_connect"
        } else {
            "network_error"
        }
    })?;
    Ok(response.status())
}

#[derive(Default)]
pub(crate) struct Cursor {
    owner: Option<super::local_profile::ProfileScope>,
    after_job: String,
    unavailable: Option<(Uuid, String, &'static str)>,
    deferred_notices: std::collections::HashMap<String, (StatusCode, std::time::Instant)>,
}

pub(crate) async fn step(state: &AuthClient, cursor: &mut Cursor) -> Option<()> {
    if state.network_reauth_required() {
        return None;
    }
    let scope = super::local_profile::profile_scope(state).await.ok()?;
    if cursor.owner.as_ref() != Some(&scope) {
        *cursor = Cursor {
            owner: Some(scope.clone()),
            ..Cursor::default()
        };
    }
    if cursor.unavailable.is_none() && !has_local_offer(&scope).await {
        return None;
    }
    let (grant, profile, device) = {
        let mut current = state.lock_session().await;
        let session = current
            .as_mut()
            .filter(|session| session.can_read_offline())?;
        let profile = profile_path(&state.data_root, &session.origin, session.user.id).ok()?;
        if profile != scope.path || session.device != scope.device {
            return None;
        }
        let unavailable = cursor
            .unavailable
            .as_ref()
            .filter(|(device, _, _)| *device == session.device);
        let mut input = serde_json::json!({
            "after_job":cursor.after_job.as_str(),
            "unavailable_job":unavailable.map(|(_, job, _)| job.as_str()),
        });
        if let Some((_, _, reason)) = unavailable {
            input["unavailable_reason"] = serde_json::json!(reason);
        }
        let mut reply: Result<Reply, super::AuthError> = session
            .request_json(state, "v1/storage/fallback/next", 8192, |url| {
                state.http.post(url).json(&input)
            })
            .await;
        // Old servers reject unknown fields. Keep local transfer functional
        // across a rolling upgrade; the new reason is optional telemetry.
        if matches!(reply, Err(super::AuthError::ValidationFailed))
            && input.get("unavailable_reason").is_some()
        {
            if input["unavailable_reason"].as_str().is_some_and(|reason| {
                matches!(
                    reason,
                    "storage_unavailable" | "claim_conflict" | "storage_disk_full"
                )
            }) {
                input["unavailable_job"] = serde_json::Value::Null;
            }
            input.as_object_mut()?.remove("unavailable_reason");
            reply = session
                .request_json(state, "v1/storage/fallback/next", 8192, |url| {
                    state.http.post(url).json(&input)
                })
                .await;
        }
        let reply = reply.ok()?;
        cursor.unavailable = None;
        let Some(grant) = reply.grant else {
            cursor.after_job.clear();
            return None;
        };
        (grant, profile, session.device)
    };
    // Rotate across jobs, including missing files, so an unavailable local
    // candidate cannot block other recordings or another device.
    cursor.after_job.clone_from(&grant.job_id);
    let copy = if let Some(release) = grant.release_id {
        artwork::prepare(state, &profile, device, grant.recording_id, release).await
    } else {
        audio_copy(state, &profile, device, grant.recording_id).await
    };
    let Some(copy) = copy else {
        eprintln!(
            "Storage upload job {}: {} local copy unavailable or verification failed",
            grant.job_id,
            if grant.release_id.is_some() {
                "artwork"
            } else {
                "audio"
            }
        );
        cursor.unavailable = Some((device, grant.job_id, "copy_unavailable"));
        return None;
    };
    let scope = super::local_profile::ProfileScope {
        path: profile,
        device,
    };
    super::local_profile::hold_profile_scope(state, &scope)
        .await
        .ok()?;
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(310))
        .build()
        .ok()?;
    let job = grant.job_id.clone();
    let kind = if grant.release_id.is_some() {
        "artwork"
    } else {
        "audio"
    };
    match send(&http, grant, copy).await {
        Ok(StatusCode::NO_CONTENT) => {
            cursor.deferred_notices.remove(&job);
            println!("Storage upload job {job}: {kind} transferred from local copy");
            Some(())
        }
        // A busy writer or an expired ticket is transient, not a missing file.
        Ok(
            status @ (StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::CONFLICT
            | StatusCode::INSUFFICIENT_STORAGE),
        ) => {
            let now = std::time::Instant::now();
            cursor
                .deferred_notices
                .retain(|_, (_, at)| now.duration_since(*at) < Duration::from_secs(300));
            let should_log = cursor
                .deferred_notices
                .get(&job)
                .is_none_or(|(previous, _)| *previous != status);
            if should_log {
                if cursor.deferred_notices.len() >= 128 {
                    cursor.deferred_notices.clear();
                }
                cursor.deferred_notices.insert(job.clone(), (status, now));
                eprintln!("Storage upload job {job}: {kind} transfer deferred, HTTP {status}");
                let reason = match status {
                    StatusCode::CONFLICT => "claim_conflict",
                    StatusCode::INSUFFICIENT_STORAGE => "storage_disk_full",
                    _ => "storage_unavailable",
                };
                cursor.unavailable = Some((device, job, reason));
            }
            None
        }
        Ok(status) => {
            let reason = if status == StatusCode::UNPROCESSABLE_ENTITY {
                "invalid_media"
            } else {
                "upload_rejected"
            };
            eprintln!("Storage upload job {job}: {kind} {reason}, HTTP {status}");
            cursor.unavailable = Some((device, job, reason));
            None
        }
        Err(reason) => {
            eprintln!("Storage upload job {job}: {kind} {reason}");
            cursor.unavailable = Some((device, job, reason));
            None
        }
    }
}

async fn has_local_offer(scope: &super::local_profile::ProfileScope) -> bool {
    // Artwork may already be in the disk cache even without any audio row.
    if scope
        .path
        .parent()
        .and_then(|path| std::fs::read_dir(path.join("artwork-cache")).ok())
        .is_some_and(|mut files| files.next().is_some())
    {
        return true;
    }
    let Ok(mut db) = super::profile_db::open_database(&scope.path).await else {
        return false;
    };
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM managed_audio)
             OR EXISTS(SELECT 1 FROM local_audio_links)
             OR EXISTS(SELECT 1 FROM local_artwork_cache)
             OR EXISTS(SELECT 1 FROM provider_observations WHERE display_cover IS NOT NULL)",
    )
    .fetch_one(&mut db)
    .await
    .unwrap_or(false)
}

async fn audio_copy(
    state: &AuthClient,
    profile: &Path,
    device: Uuid,
    recording: Uuid,
) -> Option<Payload> {
    let (managed, linked) = {
        let mut local = LocalAudioProfile::open(state, Some(profile)).await.ok()?;
        if local.device != device {
            return None;
        }
        let managed = local.verified_managed_for_playback(recording).await.ok()?;
        let linked = local.linked_for_storage(recording).await.ok()?;
        (managed, linked)
    };
    tokio::task::spawn_blocking(move || {
        managed
            .and_then(|(asset, path)| {
                let size = u64::try_from(asset.size_bytes).ok()?;
                let provenance = asset
                    .provenance
                    .as_deref()
                    .and_then(|value| serde_json::from_str::<AudioProvenance>(value).ok());
                let local_file = provenance.as_ref().is_some_and(|value| {
                    value.origin.is_none()
                        && (value.downloaded_via == Delivery::LocalImport || value.local_file)
                });
                let declared_origin_header = if local_file {
                    asset
                        .declared_import_origin
                        .as_deref()
                        .or_else(|| provenance.as_ref()?.declared_import_origin.as_deref())
                        .and_then(declared_origin_header)
                } else {
                    None
                };
                Some(LocalCopy {
                    file: open_verified(&path, size, &asset.sha256)?,
                    size: asset.size_bytes,
                    digest: hex_digest(&asset.sha256)?,
                    duration_ms: asset.duration_ms,
                    origin_header: asset.origin_header(),
                    local_file,
                    declared_origin_header,
                })
            })
            .or_else(|| linked.iter().find_map(|path| legacy::prepare(path)))
    })
    .await
    .ok()?
    .map(Into::into)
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
