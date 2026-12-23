use super::{candidates::Candidate, read_json, remove, uuid, Config, POLL};
use crate::{MusicError, PreparedAudio};
use reqwest::{Client, Method};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Transfer {
    id: String,
    username: String,
    filename: String,
    size: u64,
    bytes_transferred: u64,
    state: String,
}

impl Transfer {
    fn matches(&self, candidate: &Candidate) -> bool {
        uuid(&self.id)
            && self.username == candidate.username
            && self.filename == candidate.filename
            && self.size == candidate.size
            && self.bytes_transferred <= candidate.size
    }
    fn completed(&self) -> bool {
        self.state
            .split(',')
            .any(|s| s.trim().eq_ignore_ascii_case("completed"))
    }
    fn successful(&self) -> bool {
        self.completed()
            && self
                .state
                .split(',')
                .any(|s| s.trim().eq_ignore_ascii_case("succeeded"))
            && self.bytes_transferred == self.size
    }
}

#[derive(Deserialize)]
struct Batch {
    id: String,
    transfers: Vec<Transfer>,
}
#[derive(Deserialize)]
struct Enqueued {
    batch: Batch,
    #[serde(default)]
    failures: Vec<serde_json::Value>,
}

fn batch_id(destination: &str) -> String {
    // A process-generated unique directory plus time makes a unique batch
    // reference. Keeping it before the POST allows recovery of lost replies.
    let hash: String = Sha256::digest(format!("{destination}:{:?}", SystemTime::now()).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hash[..8],
        &hash[8..12],
        &hash[12..16],
        &hash[16..20],
        &hash[20..32]
    )
}

fn completed_file(root: &Path, candidate: &Candidate) -> Result<Option<PathBuf>, MusicError> {
    let root_canonical = root
        .canonicalize()
        .map_err(|_| MusicError::ProviderFailed)?;
    if root_canonical != root {
        return Err(MusicError::ProviderFailed);
    }
    let mut matching = None;
    let mut entries = 0;
    for entry in std::fs::read_dir(root)
        .map_err(|_| MusicError::ProviderFailed)?
        .take(2)
    {
        entries += 1;
        if entries > 1 {
            return Err(MusicError::ProviderFailed);
        }
        let entry = entry.map_err(|_| MusicError::ProviderFailed)?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|_| MusicError::ProviderFailed)?;
        if !meta.is_file()
            || meta.file_type().is_symlink()
            || path.canonicalize().ok().as_deref() != Some(path.as_path())
        {
            return Err(MusicError::ProviderFailed);
        }
        if !path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case(&candidate.extension))
            || meta.len() > candidate.size
            || matching.is_some()
        {
            return Err(MusicError::ProviderFailed);
        }
        if meta.len() == candidate.size {
            matching = Some(path);
        }
    }
    Ok(matching)
}

fn copy_audio(
    source: &Path,
    candidate: &Candidate,
    directory: &Path,
    progress: &impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let temp = tempfile::Builder::new()
        .prefix("soulseek-")
        .tempdir_in(directory)
        .map_err(|_| MusicError::ProviderFailed)?;
    let path = temp.path().join(format!("audio.{}", candidate.extension));
    let mut input = std::fs::File::open(source).map_err(|_| MusicError::ProviderFailed)?;
    if input
        .metadata()
        .map_err(|_| MusicError::ProviderFailed)?
        .len()
        != candidate.size
    {
        return Err(MusicError::ProviderFailed);
    }
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|_| MusicError::ProviderFailed)?;
    let mut total = 0_u64;
    let mut buffer = [0_u8; 65536];
    loop {
        let size = input
            .read(&mut buffer)
            .map_err(|_| MusicError::ProviderFailed)?;
        if size == 0 {
            break;
        }
        total += size as u64;
        if total > candidate.size || !progress(candidate.size) {
            return Err(MusicError::ProviderFailed);
        }
        output
            .write_all(&buffer[..size])
            .map_err(|_| MusicError::ProviderFailed)?;
    }
    if total != candidate.size {
        return Err(MusicError::ProviderFailed);
    }
    output.sync_all().map_err(|_| MusicError::ProviderFailed)?;
    Ok(PreparedAudio {
        path,
        directory: temp,
        expected_duration_ms: Some(candidate.duration_ms),
    })
}

async fn monitor(
    config: &Config,
    client: &Client,
    candidate: &Candidate,
    id: &str,
    destination: &Path,
    directory: &Path,
    progress: &impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let deadline = Instant::now() + Duration::from_secs(240);
    let mut last_progress = Instant::now();
    let mut received = 0;
    loop {
        if !progress(received) {
            return Err(MusicError::ProviderFailed);
        }
        if Instant::now() >= deadline || last_progress.elapsed() >= Duration::from_secs(75) {
            return Err(MusicError::ProviderTimeout);
        }
        let state: Transfer = read_json(config.request(
            client,
            Method::GET,
            &["transfers", "downloads", &candidate.username, id],
        )?)
        .await?;
        if state.id != id || !state.matches(candidate) {
            return Err(MusicError::ProviderFailed);
        }
        if state.bytes_transferred > received {
            received = state.bytes_transferred;
            last_progress = Instant::now();
        }
        if state.completed() {
            if !state.successful() {
                return Err(MusicError::ProviderFailed);
            }
            // slskd publishes the terminal transfer status just before moving
            // the completed file. Wait for that move, not for an incomplete path.
            for _ in 0..20 {
                if !progress(candidate.size) {
                    return Err(MusicError::ProviderFailed);
                }
                if let Some(file) = completed_file(destination, candidate)? {
                    return copy_audio(&file, candidate, directory, progress);
                }
                tokio::time::sleep(POLL).await;
            }
            return Err(MusicError::ProviderUnavailable);
        }
        tokio::time::sleep(POLL).await;
    }
}

pub(super) async fn download(
    config: &Config,
    client: &Client,
    candidate: &Candidate,
    directory: &Path,
    progress: &impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    if !progress(0) {
        return Err(MusicError::ProviderFailed);
    }
    // Each request has an isolated destination. Never scan the user's
    // library or a shared flat folder to guess which file was received.
    let staging = tempfile::Builder::new()
        .prefix("meowwave-")
        .tempdir_in(&config.downloads)
        .map_err(|_| MusicError::ProviderUnavailable)?;
    let destination = staging
        .path()
        .canonicalize()
        .map_err(|_| MusicError::ProviderUnavailable)?;
    if !destination.starts_with(&config.downloads) || destination == config.downloads {
        return Err(MusicError::ProviderFailed);
    }
    let folder = destination
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or(MusicError::ProviderFailed)?;
    let batch_id = batch_id(folder);
    let request = config
        .request(client, Method::POST, &["transfers", "downloads", "batches"])?
        .json(&json!({"id":batch_id,"username":candidate.username,
            "files":[{"filename":candidate.filename,"size":candidate.size}],
            "options":{"destination":folder}}));
    let submitted: Result<Enqueued, _> = read_json(request).await;
    let batch = match submitted {
        Ok(response) if response.failures.is_empty() => response.batch,
        Ok(_) => return Err(MusicError::ProviderUnavailable),
        Err(error) => {
            // Reply may have been lost after enqueue. Recover the exact batch
            // instead of creating a duplicate or canceling another user's job.
            let status = read_json(config.request(
                client,
                Method::GET,
                &["transfers", "downloads", "batches", &batch_id],
            )?)
            .await;
            match status {
                Ok(batch) => batch,
                Err(_) => return Err(error),
            }
        }
    };
    if batch.id != batch_id || batch.transfers.len() != 1 || !batch.transfers[0].matches(candidate)
    {
        return Err(MusicError::ProviderFailed);
    }
    let id = &batch.transfers[0].id;
    let result = monitor(
        config,
        client,
        candidate,
        id,
        &destination,
        directory,
        progress,
    )
    .await;
    if result.is_err() {
        remove(
            config,
            client,
            &["transfers", "downloads", &candidate.username, id],
        )
        .await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_states_and_isolated_file_selection() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        let c = Candidate {
            username: "peer".into(),
            filename: "share\\artist\\track.flac".into(),
            size: 8,
            duration_ms: 180_000,
            extension: "flac".into(),
            quality: 1,
        };
        assert!(completed_file(&path, &c).unwrap().is_none());
        std::fs::write(path.join("track.flac"), b"12345678").unwrap();
        assert_eq!(
            completed_file(&path, &c).unwrap(),
            Some(path.join("track.flac"))
        );
        std::fs::write(path.join("other.flac"), b"12345678").unwrap();
        assert!(completed_file(&path, &c).is_err());
        let state = Transfer {
            id: "00000000-0000-4000-8000-000000000001".into(),
            username: "peer".into(),
            filename: c.filename.clone(),
            size: 8,
            bytes_transferred: 8,
            state: "Completed, Succeeded".into(),
        };
        assert!(state.matches(&c) && state.successful());
        let failure = Transfer {
            state: "Completed, Rejected".into(),
            ..state
        };
        assert!(!failure.successful());
    }
}
