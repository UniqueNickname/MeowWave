//! Fetch verified lyric sidecars directly from an authorized Storage.
use std::{sync::atomic::Ordering, time::Duration};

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

async fn transfer(grant: Grant) -> Option<StoredLyrics> {
    let ticket = Zeroizing::new(grant.ticket);
    let digest = grant.object_key;
    if ticket.len() > 4096
        || digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || !(1..=LIMIT).contains(&grant.size_bytes)
        || grant.mime_type != "application/json"
    {
        return None;
    }
    let endpoint = server_url(&grant.endpoint).ok()?;
    if endpoint.path() != "/" {
        return None;
    }
    let url = endpoint.join(&format!("v1/objects/lyrics/{digest}")).ok()?;
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(6))
        .build()
        .ok()?;
    let mut response = http
        .get(url)
        .bearer_auth(ticket.as_str())
        .send()
        .await
        .ok()?;
    if response.status() != StatusCode::OK
        || response.content_length() != Some(grant.size_bytes)
        || response.headers().get(header::ETAG)?.to_str().ok()? != format!("\"{digest}\"")
        || response
            .headers()
            .get(header::CONTENT_TYPE)?
            .to_str()
            .ok()?
            != grant.mime_type
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len().checked_add(chunk.len())? as u64 > grant.size_bytes {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() as u64 != grant.size_bytes || !digest_matches(&bytes, &digest) {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub(crate) async fn fetch(
    state: &AuthClient,
    scope: &LocalScope,
    recording: Uuid,
    query: &LyricsQuery,
) -> Option<ResolvedLyrics> {
    if state.network_reauth_required.load(Ordering::Relaxed) {
        return None;
    }
    let grant = {
        let mut current = state.session.lock().await;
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
        reply.grant?
    };
    let stored = transfer(grant).await?;
    if stored.provider != "lrclib" || Uuid::parse_str(&stored.recording_id).ok()? != recording {
        return None;
    }
    let resolved = LrclibAdapter::decode_original(query, &stored.original).ok()?;
    if resolved.text.format != stored.format {
        return None;
    }
    Some(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_sha256_digest_and_rejects_modified_bytes() {
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(digest_matches(b"abc", expected));
        assert!(!digest_matches(b"abd", expected));
        assert!(!digest_matches(b"abc", ""));
    }
}
