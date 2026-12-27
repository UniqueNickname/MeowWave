//! Bounded streaming transfer; interrupted bytes are reused only when the
//! signed digest, strong ETag and exact remaining range all agree.
use super::{digest_bytes, object_url, Grant};
use crate::music::PreparedAudio;
use reqwest::{header, Client, StatusCode};
use sha2::{Digest, Sha256};
use std::{
    io::{Seek, SeekFrom, Write},
    time::Duration,
};
use zeroize::Zeroizing;

const ATTEMPTS: usize = 3;

#[derive(Debug, PartialEq, Eq)]
enum BodyMode {
    Full,
    Remainder,
}

fn body_mode(
    status: StatusCode,
    headers: &header::HeaderMap,
    length: Option<u64>,
    etag: &str,
    mime: &str,
    offset: u64,
    total: u64,
) -> Option<BodyMode> {
    let tag = headers.get(header::ETAG)?.to_str().ok()?;
    let actual_mime = headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
    if tag != etag || actual_mime != mime || offset >= total || total == 0 {
        return None;
    }
    match status {
        StatusCode::OK if length == Some(total) && !headers.contains_key(header::CONTENT_RANGE) => {
            Some(BodyMode::Full)
        }
        StatusCode::PARTIAL_CONTENT if offset > 0 && length == Some(total - offset) => {
            let expected = format!("bytes {offset}-{}/{}", total - 1, total);
            (headers.get(header::CONTENT_RANGE)?.to_str().ok()? == expected)
                .then_some(BodyMode::Remainder)
        }
        _ => None,
    }
}

pub(super) async fn transfer(
    grant: Grant,
    byte_budget: u64,
    progress: &impl Fn(u64) -> bool,
    recovery: Option<(
        &super::AuthClient,
        &super::ProfileScope,
        &super::recovery::Receipt,
    )>,
) -> Option<PreparedAudio> {
    let extension = super::recovery::extension(&grant.mime_type)?;
    let ticket = Zeroizing::new(grant.ticket);
    if ticket.len() > 4096
        || grant.size_bytes == 0
        || grant.size_bytes > byte_budget
        || i64::try_from(grant.size_bytes).is_err()
        || !progress(0)
    {
        return None;
    }
    let cache = grant.storage_class.as_deref() == Some("cache");
    let url = object_url(&grant.endpoint, &grant.object_key, cache)?;
    let expected = digest_bytes(&grant.object_key)?;
    let etag = format!("\"{}\"", grant.object_key);
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .read_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(300))
        .build()
        .ok()?;
    let mut directory = match recovery {
        Some((state, scope, receipt)) => {
            if let Some(audio) = super::reuse::prepare(state, scope, receipt).await {
                return Some(audio);
            }
            super::recovery::stage(scope, receipt)?
        }
        None => tempfile::Builder::new()
            .prefix("meowwave-shared-")
            .tempdir()
            .ok()?,
    };
    if !crate::library::local_audio::auto_download::free_bytes(directory.path())
        .is_some_and(|free| free >= grant.size_bytes)
    {
        return None;
    }
    let path = directory.path().join(format!("audio.{extension}"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .ok()?;
    let mut hash = Sha256::new();
    let mut size = 0_u64;
    for _ in 0..ATTEMPTS {
        if !progress(size) {
            return None;
        }
        let mut request = http.get(url.clone()).bearer_auth(ticket.as_str());
        if size > 0 {
            request = request
                .header(header::RANGE, format!("bytes={size}-"))
                .header(header::IF_RANGE, &etag);
        }
        let Ok(mut response) = request.send().await else {
            continue;
        };
        // Retry only transient transport failures. Authorization or identity
        // errors discard the temporary file; the outer poll can get a new grant.
        if response.status().is_server_error() {
            continue;
        }
        let mode = body_mode(
            response.status(),
            response.headers(),
            response.content_length(),
            &etag,
            &grant.mime_type,
            size,
            grant.size_bytes,
        )?;
        if mode == BodyMode::Full && size > 0 {
            // Some transports ignore Range. Restart rather than concatenate.
            file.set_len(0).ok()?;
            file.seek(SeekFrom::Start(0)).ok()?;
            size = 0;
            hash = Sha256::new();
            if !progress(0) {
                return None;
            }
        }
        let mut complete = false;
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    size = size.checked_add(chunk.len() as u64)?;
                    if size > grant.size_bytes || !progress(size) {
                        return None;
                    }
                    hash.update(&chunk);
                    file.write_all(&chunk).ok()?;
                }
                Ok(None) => {
                    complete = size == grant.size_bytes;
                    break;
                }
                Err(_) => break, // keep only bytes already received and hashed
            }
        }
        if complete {
            if hash.finalize().as_slice() != expected.as_slice() {
                return None;
            }
            file.flush().ok()?;
            file.sync_all().ok()?;
            drop(file);
            // Once verified, cancellation of the caller must not throw away
            // the complete permanent copy before it reaches the registry.
            if recovery.is_some() {
                directory.disable_cleanup(true);
            }
            return Some(PreparedAudio {
                path,
                directory,
                expected_duration_ms: None,
            });
        }
        // A body that reached the declared size but did not end successfully
        // is not a verified HTTP response. Never request an empty range.
        if size == grant.size_bytes {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests;
