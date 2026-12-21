//! Fetch verified lyric sidecars directly from an authorized Storage.
use std::{future::Future, time::Duration};

use meowwave_native_music::lyrics::{
    lrclib::LrclibAdapter, provider::ResolvedLyrics, LyricsQuery, StoredLyrics,
};
use reqwest::{header, Client, StatusCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{api::server_url, local_profile::LocalScope, AuthClient};

#[cfg(windows)]
pub(crate) mod upload;

const LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Deserialize)]
struct Reply {
    grant: Option<Grant>,
}

#[derive(Deserialize)]
struct Grant {
    ticket: String,
    endpoint: String,
    object_key: String,
    size_bytes: u64,
    mime_type: String,
}

fn digest_matches(bytes: &[u8], expected: &str) -> bool {
    use std::fmt::Write as _;

    let mut actual = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut actual, "{byte:02x}").expect("writing to String cannot fail");
    }
    actual == expected
}

#[derive(Debug, PartialEq, Eq)]
enum TransferError {
    /// A fresh signed grant may point to the replacement/readable object.
    Transient,
    /// Policy, identity, integrity or redirect failure. Never retry it.
    Rejected,
}

fn transient(error: reqwest::Error) -> TransferError {
    if error.is_connect() || error.is_timeout() || error.is_body() {
        TransferError::Transient
    } else {
        TransferError::Rejected
    }
}

async fn transfer(grant: Grant) -> Result<StoredLyrics, TransferError> {
    let ticket = Zeroizing::new(grant.ticket);
    let digest = grant.object_key;
    if !(1..=4096).contains(&ticket.len())
        || digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || !(1..=LIMIT).contains(&grant.size_bytes)
        || grant.mime_type != "application/json"
    {
        return Err(TransferError::Rejected);
    }
    let endpoint = server_url(&grant.endpoint).map_err(|_| TransferError::Rejected)?;
    if endpoint.path() != "/" {
        return Err(TransferError::Rejected);
    }
    let url = endpoint
        .join(&format!("v1/objects/lyrics/{digest}"))
        .map_err(|_| TransferError::Rejected)?;
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(1))
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|_| TransferError::Rejected)?;
    let mut response = http
        .get(url)
        .bearer_auth(ticket.as_str())
        .send()
        .await
        .map_err(transient)?;
    match response.status() {
        StatusCode::OK => {}
        // Storage may have replaced an object since the first ticket was
        // issued. Refresh the signed digest, never replay the old grant.
        StatusCode::NOT_FOUND
        | StatusCode::CONFLICT
        | StatusCode::SERVICE_UNAVAILABLE
        | StatusCode::BAD_GATEWAY
        | StatusCode::GATEWAY_TIMEOUT => return Err(TransferError::Transient),
        _ => return Err(TransferError::Rejected),
    }
    let etag = format!("\"{digest}\"");
    if response.content_length() != Some(grant.size_bytes)
        || response
            .headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            != Some(&etag)
        || response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            != Some(&grant.mime_type)
    {
        return Err(TransferError::Rejected);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| TransferError::Transient)?
    {
        if bytes
            .len()
            .checked_add(chunk.len())
            .ok_or(TransferError::Rejected)? as u64
            > grant.size_bytes
        {
            return Err(TransferError::Rejected);
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() as u64 != grant.size_bytes || !digest_matches(&bytes, &digest) {
        return Err(TransferError::Rejected);
    }
    serde_json::from_slice(&bytes).map_err(|_| TransferError::Rejected)
}

async fn fetch_with<F: Future<Output = Option<Grant>>>(
    mut grant: impl FnMut() -> F,
) -> Option<StoredLyrics> {
    match transfer(grant().await?).await {
        Ok(stored) => Some(stored),
        Err(TransferError::Rejected) => None,
        Err(TransferError::Transient) => {
            tokio::time::sleep(Duration::from_millis(125)).await;
            transfer(grant().await?).await.ok()
        }
    }
}

fn original(stored: StoredLyrics, recording: Uuid, query: &LyricsQuery) -> Option<ResolvedLyrics> {
    if stored.provider != "lrclib"
        || Uuid::parse_str(&stored.recording_id).ok()? != recording
        || Uuid::parse_str(&stored.asset_id).ok()?.is_nil()
        || stored.query.version_kind.as_deref().unwrap_or("original")
            != query.version_kind.as_deref().unwrap_or("original")
    {
        return None;
    }
    let resolved = LrclibAdapter::decode_original(query, &stored.original).ok()?;
    (resolved.text.format == stored.format).then_some(resolved)
}

pub(crate) async fn fetch(
    state: &AuthClient,
    scope: &LocalScope,
    recording: Uuid,
    query: &LyricsQuery,
) -> Option<ResolvedLyrics> {
    let stored = fetch_with(|| async move {
        if state.network_reauth_required() {
            return None;
        }
        let mut current = state.lock_session().await;
        let session = current
            .as_mut()
            .filter(|s| s.can_read_offline() && scope.matches(s))?;
        let reply: Reply = session
            .request_json(state, "v1/storage/lyrics-ticket", 8192, |url| {
                state
                    .http
                    .post(url)
                    .json(&serde_json::json!({"recording_id": recording}))
            })
            .await
            .ok()?;
        reply.grant
    })
    .await?;
    let current = state.lock_session().await;
    current
        .as_ref()
        .filter(|s| s.can_read_offline() && scope.matches(s))?;
    original(stored, recording, query)
}

#[cfg(test)]
mod tests;
