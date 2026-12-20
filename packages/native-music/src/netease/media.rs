use std::{
    io::Write,
    path::Path,
    time::{Duration, SystemTime},
};

use reqwest::{header, redirect, Client, Response, StatusCode};

use crate::{
    provider_registry::{diagnostics, DomainRole, ProviderId},
    ytdlp::netease::Grant,
    MusicError, PreparedAudio,
};

use super::{in_cooldown, network_error, status_error};

const MAX_AUDIO: u64 = 128 * 1024 * 1024;

fn runtime() -> Result<tokio::runtime::Runtime, MusicError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| MusicError::ProviderFailed)
}

async fn request(grant: &Grant, sample: bool) -> Result<Response, MusicError> {
    if in_cooldown() {
        return Err(MusicError::DiscoveryBusy);
    }
    let client = Client::builder()
        .redirect(redirect::Policy::none())
        .timeout(Duration::from_secs(if sample { 15 } else { 90 }))
        .build()
        .map_err(network_error)?;
    let mut request = client.get(grant.url.clone());
    if sample {
        request = request.header(header::RANGE, "bytes=0-4095");
    }
    let response = crate::transport::send(request)
        .await
        .map_err(network_error)?;
    if let Some(host) = response.url().host_str() {
        diagnostics::record(ProviderId::Netease, DomainRole::Media, host);
    }
    let status = response.status();
    if !(status == StatusCode::OK || sample && status == StatusCode::PARTIAL_CONTENT) {
        return Err(status_error(
            status.as_u16(),
            crate::retry_after::delay(response.headers(), SystemTime::now()),
        ));
    }
    Ok(response)
}

fn audio_header(bytes: &[u8], extension: &str) -> bool {
    match extension {
        "mp3" => {
            bytes.starts_with(b"ID3")
                || bytes
                    .get(..2)
                    .is_some_and(|pair| pair[0] == 0xff && pair[1] & 0xe0 == 0xe0)
        }
        "m4a" => bytes.get(4..8) == Some(b"ftyp"),
        _ => false,
    }
}

pub(super) fn probe(grant: Grant, current: &impl Fn() -> bool) -> Result<(), MusicError> {
    runtime()?.block_on(async {
        let probe = async {
            let mut response = request(&grant, true).await?;
            let mut prefix = Vec::new();
            while prefix.len() < 8 {
                let chunk = response
                    .chunk()
                    .await
                    .map_err(network_error)?
                    .ok_or(MusicError::ProviderFailed)?;
                prefix.extend_from_slice(&chunk[..chunk.len().min(8 - prefix.len())]);
            }
            if audio_header(&prefix, grant.extension) {
                Ok(())
            } else {
                Err(MusicError::ProviderFailed)
            }
        };
        tokio::select! {
            biased;
            _ = crate::transport::canceled(current) => Err(MusicError::ProviderFailed),
            result = probe => result,
        }
    })
}

pub(super) fn prepare(
    grant: Grant,
    expected: u64,
    root: Option<&Path>,
    progress: impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("meowwave-netease-");
    let directory = match root {
        Some(root) => builder.tempdir_in(root),
        None => builder.tempdir(),
    }
    .map_err(|_| MusicError::ProviderFailed)?;
    let path = directory.path().join(format!("audio.{}", grant.extension));
    runtime()?.block_on(async {
        let length = std::cell::Cell::new(0_u64);
        let transfer = async {
            let mut response = request(&grant, false).await?;
            let declared = response.content_length();
            if declared.is_some_and(|bytes| !(8..=MAX_AUDIO).contains(&bytes)) {
                return Err(MusicError::ProviderFailed);
            }
            let mut file = std::fs::File::create(&path).map_err(|_| MusicError::ProviderFailed)?;
            let mut header = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(network_error)? {
                let total = length.get().saturating_add(chunk.len() as u64);
                if total > MAX_AUDIO || !progress(total) {
                    return Err(MusicError::ProviderFailed);
                }
                if header.len() < 8 {
                    header.extend_from_slice(&chunk[..chunk.len().min(8 - header.len())]);
                    if header.len() == 8 && !audio_header(&header, grant.extension) {
                        return Err(MusicError::ProviderFailed);
                    }
                }
                file.write_all(&chunk).map_err(|_| MusicError::ProviderFailed)?;
                length.set(total);
            }
            if length.get() < 8 || declared.is_some_and(|bytes| bytes != length.get()) {
                return Err(MusicError::ProviderFailed);
            }
            file.flush().map_err(|_| MusicError::ProviderFailed)
        };
        tokio::select! {
            biased;
            _ = async {
                while progress(length.get()) { tokio::time::sleep(Duration::from_millis(75)).await; }
            } => Err(MusicError::ProviderFailed),
            result = transfer => result,
        }
    })?;
    Ok(PreparedAudio {
        path,
        directory,
        expected_duration_ms: Some(expected),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_html_and_mismatched_extensions() {
        assert!(audio_header(b"ID3-xxxx", "mp3"));
        assert!(audio_header(b"\0\0\0 ftyp", "m4a"));
        assert!(!audio_header(b"<html>no", "mp3"));
        assert!(!audio_header(b"ID3-xxxx", "m4a"));
    }
}
